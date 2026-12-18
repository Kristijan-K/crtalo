//! `crtalo.ask` on the Rust engine (docs/next/script-pause.md sections 1-2, script-workspaces.md section 7): the run
//! stops at the call, its state is saved to bytes, and a resumed run continues from the same line with the answer as
//! the call's result. The same answer shape, store and budgets as the TypeScript engine (script_pause.rs,
//! headless/pause.rs).
//!
//! The host function is asynchronous and idempotent. On the first run it never resolves: the calling thread, which
//! owns the draft, is told (`Work::Pause`), renders the crops, and suspends the program at this line with psychoscript's
//! `Suspender`. The program's saved state comes back from `run_resumable`. On resume the same call is made again
//! (an idempotent call is replayed), and it answers from the saved answer instead of pausing again.
//!
//! A refused pause (a run that may not pause, a bad request, a cancelled run, or a suspend psychoscript refuses)
//! never leaves the program waiting: the call throws, and the program sees it as a catchable error.
use super::script::{self, Progress, Request, Work};
use super::script_pause::{self, MAX_SNAPSHOT_BYTES, Paused};
use super::{Draft, Host};
use psychoscript::{Call, HostError, HostFunction, HostResult, HostValue, RunOutcome, Suspender};
use serde_json::{Map, Value};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context as TaskContext, Poll, Waker};

/// The call a Rust run pauses in, as the saved record names it.
const CALL: &str = "crtalo.ask";
/// The hidden error hook's name, as the saved record names it.
const ERROR_CALL: &str = "crtalo.error_pause";
/// The message a cancelled run throws (the same text the TypeScript engine uses).
const CANCELLED: &str = "the run was cancelled";

/// What one run's `ask` calls share: whether the run may pause, its cancel flag, the answer a resumed run's
/// interrupted call returns, the suspender of the program, and the pause the calling thread made.
pub(super) struct Shared {
    pausable: bool,
    error_pause: bool,
    cancel: Option<Arc<AtomicBool>>,
    answer: Mutex<Option<Value>>,
    suspender: Mutex<Option<Suspender>>,
    wait: Mutex<Wait>,
    paused: Mutex<Option<Paused>>,
}

/// The waker of a pending `ask`, and the message that ends the wait without a pause.
#[derive(Default)]
struct Wait {
    waker: Option<Waker>,
    failure: Option<String>,
}

fn guard<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    /// The shared state of one run segment. `answer` is set when the segment resumes a paused run.
    pub(super) fn new(
        pausable: bool,
        error_pause: bool,
        cancel: Option<Arc<AtomicBool>>,
        answer: Option<Value>,
    ) -> Arc<Self> {
        Arc::new(Self {
            pausable,
            error_pause,
            cancel,
            answer: Mutex::new(answer),
            suspender: Mutex::new(None),
            wait: Mutex::new(Wait::default()),
            paused: Mutex::new(None),
        })
    }

    /// The program's suspender, once the program exists.
    pub(super) fn set_suspender(&self, suspender: Suspender) {
        *guard(&self.suspender) = Some(suspender);
    }

    /// The pause the calling thread made, if the run paused. Its state is filled in by the caller.
    pub(super) fn take_pause(&self) -> Option<Paused> {
        guard(&self.paused).take()
    }

    /// Ends a pending `ask` with a thrown error and wakes the program to see it.
    fn fail(&self, message: String) {
        let mut wait = guard(&self.wait);
        wait.failure = Some(message);
        if let Some(waker) = wait.waker.take() {
            waker.wake();
        }
    }
}

/// The result of one `crtalo.ask` call: answered at once, or waiting for the pause to resolve it.
enum Ask {
    Ready(Option<HostResult>),
    Waiting(Arc<Shared>),
}

impl Future for Ask {
    type Output = HostResult;

    fn poll(self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<HostResult> {
        match self.get_mut() {
            Ask::Ready(slot) => Poll::Ready(
                slot.take()
                    .unwrap_or_else(|| Err(HostError::located("Error", "crtalo.ask: no answer"))),
            ),
            Ask::Waiting(shared) => {
                let mut wait = guard(&shared.wait);
                if let Some(message) = wait.failure.take() {
                    return Poll::Ready(Err(HostError::located("Error", message)));
                }
                // Nothing resolves a waiting ask but a failure: the run waits here until it is suspended.
                wait.waker = Some(cx.waker().clone());
                Poll::Pending
            }
        }
    }
}

/// `crtalo.ask(args)` on the Rust engine: asynchronous and idempotent (see the module note).
pub(super) fn ask_function(tx: mpsc::Sender<Request>, shared: Arc<Shared>) -> HostFunction {
    HostFunction::new_async(move |args: Vec<HostValue>, _call: Call| {
        begin(&tx, &shared, args.first())
    })
    .idempotent()
}

/// The hidden `__crtalo_error_pause(args)` hook of `on_error: "pause"`: async and idempotent like `crtalo.ask`.
pub(super) fn error_function(tx: mpsc::Sender<Request>, shared: Arc<Shared>) -> HostFunction {
    HostFunction::new_async(move |args: Vec<HostValue>, _call: Call| {
        begin_error(&tx, &shared, args.first())
    })
    .idempotent()
}

/// The first part of an error-hook call: an answer from a resumed run, a refusal, or a request to pause here.
fn begin_error(tx: &mpsc::Sender<Request>, shared: &Arc<Shared>, arg: Option<&HostValue>) -> Ask {
    if let Some(answer) = guard(&shared.answer).take() {
        return Ask::Ready(Some(Ok(HostValue::from_json(&answer))));
    }
    if !shared.pausable || !shared.error_pause {
        return Ask::Ready(Some(Err(HostError::located(
            "Error",
            script_pause::ERROR_REFUSED,
        ))));
    }
    let error = match script::plain(arg) {
        Some(args) => script_pause::decode_error(&args),
        None => script_pause::decode_error(&Value::Null),
    };
    let (reply, _answer) = mpsc::channel();
    let sent = tx.send(Request {
        work: Work::ErrorPause {
            error,
            shared: shared.clone(),
        },
        reply,
    });
    match sent {
        Ok(()) => Ask::Waiting(shared.clone()),
        Err(_) => Ask::Ready(Some(Err(HostError::located(
            "Error",
            "script: the drawing is not reachable from here",
        )))),
    }
}

/// The first part of an `ask` call: an answer from a resumed run, a refusal, or a request to the calling thread to
/// pause the run here.
fn begin(tx: &mpsc::Sender<Request>, shared: &Arc<Shared>, arg: Option<&HostValue>) -> Ask {
    if let Some(answer) = guard(&shared.answer).take() {
        return Ask::Ready(Some(Ok(HostValue::from_json(&answer))));
    }
    if !shared.pausable {
        return Ask::Ready(Some(Err(HostError::located(
            "Error",
            script_pause::REFUSED,
        ))));
    }
    let request = match script::plain(arg).map(|args| script_pause::request(&args)) {
        Some(Ok(request)) => request,
        Some(Err(message)) => {
            return Ask::Ready(Some(Err(HostError::located("Error", message))));
        }
        None => {
            return Ask::Ready(Some(Err(HostError::located(
                "TypeError",
                "crtalo.ask: the arguments must be an object of plain data",
            ))));
        }
    };
    let (reply, _answer) = mpsc::channel();
    let sent = tx.send(Request {
        work: Work::Pause {
            ask: request,
            shared: shared.clone(),
        },
        reply,
    });
    match sent {
        Ok(()) => Ask::Waiting(shared.clone()),
        Err(_) => Ask::Ready(Some(Err(HostError::located(
            "Error",
            "script: the drawing is not reachable from here",
        )))),
    }
}

/// The calling thread's half of a pause: renders the crops while the draft is this run's, then suspends the program
/// at the call. A suspend that fails, or a cancelled run, ends the wait with a thrown error instead.
pub(super) fn pause(
    progress: &mut Progress,
    draft: &mut Draft,
    host: &mut dyn Host,
    mut ask: Value,
    shared: &Shared,
) -> script::Reply {
    let pictures = script_pause::render_crops(progress, draft, host, &mut ask);
    *guard(&shared.paused) = Some(Paused {
        kind: "ask".into(),
        state: Vec::new(),
        call: CALL.to_owned(),
        ask,
        memory: Map::new(),
        pictures,
        error: None,
        failed_call: None,
        error_pause: shared.error_pause,
    });
    let stopped = if script::cancelled(&shared.cancel) {
        Err(CANCELLED.to_owned())
    } else {
        let suspender = guard(&shared.suspender).clone();
        match suspender {
            None => Err("crtalo.ask: the program is not running, so it cannot pause".to_owned()),
            Some(suspender) => match suspender.suspend(Some(MAX_SNAPSHOT_BYTES)) {
                Ok(RunOutcome::Suspended(_)) => Ok(()),
                Ok(RunOutcome::Done(_)) => Err("the run ended before it could pause".to_owned()),
                Err(error) => Err(error.message),
            },
        }
    };
    if let Err(message) = stopped {
        guard(&shared.paused).take();
        shared.fail(message);
    }
    Ok(Value::Null)
}

/// The calling thread's half of an error pause: renders one picture of the draft, records the error and its failed
/// call, then suspends the program at the hidden error hook. A suspend that fails ends the wait with a thrown error.
pub(super) fn pause_error(
    progress: &mut Progress,
    draft: &mut Draft,
    host: &mut dyn Host,
    error: Value,
    shared: &Shared,
) -> script::Reply {
    let failed_call = progress.failed_call();
    let mut pictures = Vec::new();
    let before = progress.pictures.len() + progress.pictures_dropped;
    if progress
        .tool(draft, host, "look", &serde_json::json!({}))
        .is_ok()
        && progress.pictures.len() + progress.pictures_dropped > before
        && let Some(picture) = progress.pictures.last()
    {
        pictures.push(picture.clone());
    }
    *guard(&shared.paused) = Some(Paused {
        kind: "error".into(),
        state: Vec::new(),
        call: ERROR_CALL.to_owned(),
        ask: serde_json::json!({}),
        memory: Map::new(),
        pictures,
        error: Some(error),
        failed_call,
        error_pause: shared.error_pause,
    });
    let stopped = if script::cancelled(&shared.cancel) {
        Err(CANCELLED.to_owned())
    } else {
        let suspender = guard(&shared.suspender).clone();
        match suspender {
            None => {
                Err("on_error pause: the program is not running, so it cannot pause".to_owned())
            }
            Some(suspender) => match suspender.suspend(Some(MAX_SNAPSHOT_BYTES)) {
                Ok(RunOutcome::Suspended(_)) => Ok(()),
                Ok(RunOutcome::Done(_)) => Err("the run ended before it could pause".to_owned()),
                Err(error) => Err(error.message),
            },
        }
    };
    if let Err(message) = stopped {
        guard(&shared.paused).take();
        shared.fail(message);
    }
    Ok(Value::Null)
}
