//! Pausing, resuming and ending a run from the window while its tool calls are in flight.
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

/// How long one tool call waits for a paused person before asking the model to wait.
pub const CALL_WAIT: Duration = Duration::from_secs(25);
/// A forgotten pause ends by itself, so a run cannot hang forever.
pub const MAX_PAUSE: Duration = Duration::from_secs(600);

pub const PEN_MESSAGE: &str =
    "The person has the pen. Nothing was changed. Wait, then make the same call again.";

#[derive(Default, Debug)]
struct Inner {
    paused_at: Option<Instant>,
    paused_before: Duration,
    stopped: bool,
    reported: bool,
}

impl Inner {
    /// Ends a pause that outlived its bound.
    fn expire(&mut self, now: Instant, limit: Duration) {
        if let Some(start) = self.paused_at
            && now.saturating_duration_since(start) >= limit
        {
            self.paused_before += limit;
            self.paused_at = None;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gate {
    Open,
    Paused,
    Stopped,
}

#[derive(Debug)]
pub struct Control {
    inner: Mutex<Inner>,
    changed: Condvar,
    max_pause: Duration,
}

impl Default for Control {
    fn default() -> Self {
        Self {
            inner: Mutex::default(),
            changed: Condvar::new(),
            max_pause: MAX_PAUSE,
        }
    }
}

#[allow(dead_code)] // Pause/resume are called by the incoming editor controls.
impl Control {
    #[cfg(test)]
    pub fn with_max_pause(max_pause: Duration) -> Self {
        Self {
            max_pause,
            ..Self::default()
        }
    }

    /// Returns false when already paused or ended.
    pub fn pause(&self) -> bool {
        let Ok(mut inner) = self.inner.lock() else {
            return false;
        };
        inner.expire(Instant::now(), self.max_pause);
        if inner.stopped || inner.paused_at.is_some() {
            return false;
        }
        inner.paused_at = Some(Instant::now());
        true
    }

    pub fn resume(&self) -> bool {
        let Ok(mut inner) = self.inner.lock() else {
            return false;
        };
        let Some(start) = inner.paused_at.take() else {
            return false;
        };
        inner.paused_before += start.elapsed().min(self.max_pause);
        self.changed.notify_all();
        true
    }

    pub fn is_paused(&self) -> bool {
        self.inner.lock().is_ok_and(|mut inner| {
            inner.expire(Instant::now(), self.max_pause);
            inner.paused_at.is_some()
        })
    }

    /// Ends the run: waiting calls return and later ones are refused.
    pub fn stop(&self) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.stopped = true;
        }
        self.changed.notify_all();
    }

    pub fn stopped(&self) -> bool {
        self.inner.lock().map_or(true, |inner| inner.stopped)
    }

    /// Time spent paused, which does not count against a run's deadline.
    pub fn paused_for(&self) -> Duration {
        self.inner.lock().map_or(Duration::ZERO, |mut inner| {
            inner.expire(Instant::now(), self.max_pause);
            inner.paused_before
                + inner
                    .paused_at
                    .map_or(Duration::ZERO, |start| start.elapsed())
        })
    }

    /// Waits while paused, for at most the given time.
    pub fn wait(&self, limit: Duration) -> Gate {
        let start = Instant::now();
        let Ok(mut inner) = self.inner.lock() else {
            return Gate::Stopped;
        };
        loop {
            inner.expire(Instant::now(), self.max_pause);
            if inner.stopped {
                return Gate::Stopped;
            }
            if inner.paused_at.is_none() {
                return Gate::Open;
            }
            let Some(left) = limit.checked_sub(start.elapsed()).filter(|d| !d.is_zero()) else {
                return Gate::Paused;
            };
            match self
                .changed
                .wait_timeout(inner, left.min(Duration::from_secs(1)))
            {
                Ok((next, _)) => inner = next,
                Err(_) => return Gate::Stopped,
            }
        }
    }

    /// Sleeps, or returns early when the run is ended.
    pub fn sleep(&self, time: Duration) {
        let start = Instant::now();
        let Ok(mut inner) = self.inner.lock() else {
            return;
        };
        while !inner.stopped {
            let Some(left) = time.checked_sub(start.elapsed()).filter(|d| !d.is_zero()) else {
                return;
            };
            match self.changed.wait_timeout(inner, left) {
                Ok((next, _)) => inner = next,
                Err(_) => return,
            }
        }
    }

    /// True for the first caller only: a run reports exactly one ending.
    pub fn report(&self) -> bool {
        self.inner
            .lock()
            .is_ok_and(|mut inner| !std::mem::replace(&mut inner.reported, true))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    const SHORT: Duration = Duration::from_millis(40);

    #[test]
    fn calls_wait_while_paused_and_continue_after() {
        let control = Arc::new(Control::default());
        assert_eq!(control.wait(SHORT), Gate::Open);
        assert!(control.pause() && !control.pause() && control.is_paused());
        assert_eq!(
            control.wait(SHORT),
            Gate::Paused,
            "the wait itself is bounded"
        );
        let other = control.clone();
        let waiting = std::thread::spawn(move || other.wait(Duration::from_secs(20)));
        std::thread::sleep(SHORT);
        assert!(control.resume() && !control.resume());
        assert_eq!(waiting.join().unwrap(), Gate::Open);
        assert!(control.paused_for() >= SHORT);
    }

    #[test]
    fn stopping_releases_everyone_and_only_one_ending_is_reported() {
        let control = Arc::new(Control::default());
        control.pause();
        let (a, b) = (control.clone(), control.clone());
        let waiting = std::thread::spawn(move || a.wait(Duration::from_secs(20)));
        let sleeping = std::thread::spawn(move || b.sleep(Duration::from_secs(20)));
        std::thread::sleep(SHORT);
        control.stop();
        assert_eq!(waiting.join().unwrap(), Gate::Stopped);
        sleeping.join().unwrap();
        assert!(control.stopped() && !control.pause());
        assert!(control.report() && !control.report());
    }

    #[test]
    fn a_forgotten_pause_ends_by_itself() {
        let control = Control::with_max_pause(SHORT);
        control.pause();
        assert_eq!(control.wait(Duration::from_secs(20)), Gate::Open);
        assert!(!control.is_paused());
        assert_eq!(control.paused_for(), SHORT);
    }
}
