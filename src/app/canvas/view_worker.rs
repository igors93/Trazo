//! Bounded background view worker pool with cooperative cancellation (T-31, T-32).
//!
//! Each view owns one [`Latest`] slot holding at most one running job, one latest
//! pending input and one completed result. Superseded generations cancel the old
//! work cooperatively and never overwrite newer frames.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak, mpsc};

type Task = Box<dyn FnOnce() + Send>;

/// Cooperative cancellation token whose Arc identity also names a generation.
#[derive(Clone, Default)]
pub(crate) struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub(crate) fn cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }

    pub(crate) fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

struct Pool {
    send: mpsc::SyncSender<Task>,
}

impl Pool {
    fn shared() -> Result<&'static Self, String> {
        static POOL: OnceLock<Result<Pool, String>> = OnceLock::new();
        POOL.get_or_init(|| {
            let (send, receive) = mpsc::sync_channel::<Task>(32);
            let receive = Arc::new(Mutex::new(receive));
            let mut started = 0usize;
            for n in 0..2 {
                let receive = Arc::clone(&receive);
                if std::thread::Builder::new()
                    .name(format!("trazo-view-{n}"))
                    .spawn(move || {
                        loop {
                            let task = match receive.lock() {
                                Ok(r) => r.recv(),
                                Err(_) => return,
                            };
                            match task {
                                Ok(task) => {
                                    // Never let a single task panic kill a shared pool worker thread.
                                    let _ = catch_unwind(AssertUnwindSafe(task));
                                }
                                Err(_) => return,
                            }
                        }
                    })
                    .is_ok()
                {
                    started += 1;
                }
            }
            if started == 0 {
                Err("Não foi possível iniciar os workers de vista.".to_owned())
            } else {
                Ok(Pool { send })
            }
        })
        .as_ref()
        .map_err(Clone::clone)
    }
}

struct Request<I> {
    input: I,
    token: Cancel,
}

type RenderFn<I, O> = Box<dyn FnMut(I, &Cancel) -> Option<O> + Send>;

struct State<I, O> {
    pending: Option<Request<I>>,
    current: Cancel,
    ready: Option<O>,
    error: Option<String>,
    running: bool,
    render: Option<RenderFn<I, O>>,
}

/// Latest-wins asynchronous worker slot for view tessellation and section generation.
pub(crate) struct Latest<I: Send + 'static, O: Send + 'static> {
    state: Arc<Mutex<State<I, O>>>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl<I: Send + 'static, O: Send + 'static> Latest<I, O> {
    pub(crate) fn new(
        render: impl FnMut(I, &Cancel) -> Option<O> + Send + 'static,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        Self {
            state: Arc::new(Mutex::new(State {
                pending: None,
                current: Cancel::default(),
                ready: None,
                error: None,
                running: false,
                render: Some(Box::new(render)),
            })),
            wake: Arc::new(wake),
        }
    }

    /// Queues a new input, cancelling any running generation immediately.
    pub(crate) fn request(&self, input: I) {
        if let Ok(mut s) = self.state.lock() {
            s.current.cancel();
            s.current = Cancel::default();
            s.pending = Some(Request {
                input,
                token: s.current.clone(),
            });
            s.ready = None;
            s.error = None;
        }
    }

    /// Cancels in-flight work and clears any queued/ready output.
    pub(crate) fn cancel_all(&self) {
        if let Ok(mut s) = self.state.lock() {
            s.current.cancel();
            s.current = Cancel::default();
            s.pending = None;
            s.ready = None;
            s.error = None;
        }
    }

    pub(crate) fn busy(&self) -> bool {
        self.state
            .lock()
            .is_ok_and(|s| s.running || s.pending.is_some())
    }

    pub(crate) fn take(&self) -> Option<O> {
        self.state.lock().ok()?.ready.take()
    }

    /// Starts running pending work on the shared pool.
    /// Returns `Ok(true)` when work is running or nothing is pending, and
    /// `Ok(false)` when the pool channel was transiently full (callers should
    /// retry on the next frame instead of stranding the pending request).
    pub(crate) fn start(&self) -> Result<bool, String> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| "Estado do worker de vista indisponível.".to_owned())?;
        if state.running || state.pending.is_none() {
            return Ok(true);
        }
        let pool = Pool::shared()?;
        state.running = true;
        let weak = Arc::downgrade(&self.state);
        let wake = Arc::clone(&self.wake);
        match pool.send.try_send(Box::new(move || Self::run(weak, wake))) {
            Ok(()) => Ok(true),
            Err(mpsc::TrySendError::Full(_)) => {
                state.running = false;
                Ok(false)
            }
            Err(mpsc::TrySendError::Disconnected(_)) => {
                state.running = false;
                Err("Workers de vista encerrados.".to_owned())
            }
        }
    }

    fn run(weak: Weak<Mutex<State<I, O>>>, wake: Arc<dyn Fn() + Send + Sync>) {
        struct RunGuard<I, O> {
            state: Arc<Mutex<State<I, O>>>,
            render: Option<RenderFn<I, O>>,
        }
        impl<I, O> Drop for RunGuard<I, O> {
            fn drop(&mut self) {
                let mut s = self
                    .state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if let Some(render) = self.render.take() {
                    s.render = Some(render);
                }
                s.running = false;
            }
        }

        let Some(state) = weak.upgrade() else {
            return;
        };
        let render = {
            let mut s = state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            s.render.take()
        };
        let Some(render) = render else {
            let mut s = state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            s.running = false;
            return;
        };
        // Restores `render` and clears `running` even if a job panics mid-flight.
        let mut guard = RunGuard {
            state: Arc::clone(&state),
            render: Some(render),
        };

        loop {
            let next = {
                let mut s = guard
                    .state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                s.pending.take()
            };
            let Some(req) = next else {
                return;
            };
            if req.token.cancelled() {
                continue;
            }
            let Some(render_fn) = guard.render.as_mut() else {
                return;
            };
            let outcome = catch_unwind(AssertUnwindSafe(|| render_fn(req.input, &req.token)));
            if req.token.cancelled() {
                continue;
            }
            let mut should_wake = false;
            {
                let mut s = guard
                    .state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if s.current.same(&req.token) {
                    match outcome {
                        Ok(out) => {
                            s.ready = out;
                            should_wake = s.ready.is_some();
                        }
                        Err(_) => {
                            s.ready = None;
                            s.error = Some(
                                "Erro interno ao atualizar vista em segundo plano.".to_owned(),
                            );
                            should_wake = true;
                        }
                    }
                }
            }
            if should_wake {
                wake();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::time::{Duration, Instant};

    #[test]
    fn latest_discards_superseded_requests_and_returns_newest() {
        let woke = Arc::new(AtomicUsize::new(0));
        let woke_clone = Arc::clone(&woke);
        let worker = Latest::new(
            |n: u32, cancel: &Cancel| {
                for _ in 0..5 {
                    if cancel.cancelled() {
                        return None;
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
                Some(n * 10)
            },
            move || {
                woke_clone.fetch_add(1, Ordering::Relaxed);
            },
        );

        worker.request(1);
        worker.start().unwrap();
        worker.request(2);
        worker.request(3);
        worker.start().unwrap();

        let deadline = Instant::now() + Duration::from_secs(3);
        let mut got = None;
        while Instant::now() < deadline {
            if let Some(v) = worker.take() {
                got = Some(v);
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(got, Some(30));
        assert!(woke.load(Ordering::Relaxed) >= 1);
    }

    #[test]
    fn latest_recovers_render_closure_and_running_flag_after_panic() {
        let woke = Arc::new(AtomicUsize::new(0));
        let woke_clone = Arc::clone(&woke);
        let worker = Latest::new(
            |n: u32, _cancel: &Cancel| {
                if n == 1 {
                    panic!("simulated worker panic");
                }
                Some(n * 100)
            },
            move || {
                woke_clone.fetch_add(1, Ordering::Relaxed);
            },
        );

        worker.request(1);
        assert!(worker.start().unwrap());
        let deadline = Instant::now() + Duration::from_secs(3);
        while worker.busy() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            !worker.busy(),
            "worker must clear running flag after a panic"
        );

        // Subsequent job must still succeed using the restored render closure.
        worker.request(4);
        assert!(worker.start().unwrap());
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut got = None;
        while Instant::now() < deadline {
            if let Some(v) = worker.take() {
                got = Some(v);
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(got, Some(400));
    }
}
