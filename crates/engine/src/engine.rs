use std::io;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use marathon_core::protocol::{Holder, Reply, Request, Status};
use marathon_core::{Keeper, Mode, Session, TimeZone, Timestamp};
use marathon_power::Assertion;

/// Called with the new status after every change, outside the engine lock.
pub type Listener = Box<dyn Fn(&Status) + Send + Sync>;

/// Longest the deadline thread waits before re-reading the wall clock.
/// Thread waits run on a clock that pauses while the Mac sleeps, so this
/// bounds how late an expiry is noticed after waking when nobody calls
/// [`Engine::recheck`]. It only applies while a timed session is running:
/// with no deadline the thread sleeps until something changes.
const MAX_WAIT: Duration = Duration::from_secs(60);

/// Owns the session and the single assertion that backs it.
#[derive(Clone)]
pub struct Engine {
    inner: Arc<Inner>,
}

struct Inner {
    state: Mutex<State>,
    changed: Condvar,
    holder: Holder,
    listener: Listener,
}

#[derive(Default)]
struct State {
    keeper: Keeper,
    held: Option<Assertion>,
}

impl Engine {
    /// Creates the engine and its deadline thread.
    pub fn new(holder: Holder, listener: Listener) -> Self {
        let engine = Engine {
            inner: Arc::new(Inner {
                state: Mutex::default(),
                changed: Condvar::new(),
                holder,
                listener,
            }),
        };
        let e = engine.clone();
        thread::Builder::new()
            .name("marathon-deadline".into())
            .spawn(move || e.deadline_loop())
            .expect("spawn deadline thread");
        engine
    }

    pub fn status(&self) -> Status {
        self.inner.status(&self.lock())
    }

    /// Starts or replaces the session.
    pub fn start(&self, session: Session) -> io::Result<Status> {
        self.update(|k, now| k.start(session, now))
    }

    pub fn stop(&self) -> Status {
        // Releasing an assertion cannot fail.
        self.update(|k, _| k.stop())
            .unwrap_or_else(|_| self.status())
    }

    /// Re-reads the wall clock, ending a session whose deadline passed
    /// (for example while the Mac slept). Call it on wake.
    pub fn recheck(&self) {
        let _ = self.update(|k, now| k.tick(now));
    }

    /// Answers one IPC request.
    pub fn handle(&self, req: Request) -> Reply {
        match req {
            Request::Status => Ok(self.status()),
            Request::Off => Ok(self.stop()),
            Request::On {
                mode,
                until,
                source,
            } => self
                .start(Session {
                    mode,
                    started: Timestamp::now(),
                    until,
                    source,
                })
                .map_err(|e| e.to_string()),
            Request::Handover => match self.inner.holder {
                Holder::App => Err("the app does not hand over its session".into()),
                Holder::Cli => {
                    let before = self.status();
                    self.stop();
                    Ok(before)
                }
            },
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.inner.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Applies `change`, makes the held assertion match the session, wakes
    /// the deadline thread and tells the listener.
    fn update(&self, change: impl FnOnce(&mut Keeper, Timestamp) -> bool) -> io::Result<Status> {
        let mut st = self.lock();
        if !change(&mut st.keeper, Timestamp::now()) {
            return Ok(self.inner.status(&st));
        }
        let result = st.sync_assertion();
        if result.is_err() {
            st.keeper.stop();
            st.held = None;
        }
        let status = self.inner.status(&st);
        drop(st);
        self.inner.changed.notify_all();
        (self.inner.listener)(&status);
        result.map(|()| status)
    }

    fn deadline_loop(&self) {
        let mut st = self.lock();
        loop {
            let now = Timestamp::now();
            if st.keeper.session().is_some_and(|s| s.is_expired(now)) {
                drop(st);
                self.recheck();
                st = self.lock();
                continue;
            }
            let cv = &self.inner.changed;
            st = match st.keeper.next_deadline_in(now) {
                None => cv.wait(st).unwrap_or_else(|e| e.into_inner()),
                Some(d) => {
                    cv.wait_timeout(st, d.min(MAX_WAIT))
                        .unwrap_or_else(|e| e.into_inner())
                        .0
                }
            };
        }
    }
}

impl Inner {
    fn status(&self, st: &State) -> Status {
        Status::of(&st.keeper, Timestamp::now(), self.holder)
    }
}

impl State {
    /// Holds exactly one assertion matching the session, or none. A new
    /// assertion is created before the old one is dropped, so replacing a
    /// session never leaves a gap.
    fn sync_assertion(&mut self) -> io::Result<()> {
        self.held = match self.keeper.session() {
            None => None,
            Some(s) => Some(Assertion::new(s.mode.assertion_type(), &assertion_name(s))?),
        };
        Ok(())
    }
}

/// The name shown by `pmset -g assertions`, e.g. "Marathon (cli) until 17:30".
fn assertion_name(s: &Session) -> String {
    let what = match s.mode {
        Mode::Display => "display and system awake",
        Mode::System => "system awake",
    };
    match s.until {
        Some(u) => {
            let local = TimeZone::system().to_datetime(u);
            format!(
                "Marathon ({}): {what} until {}",
                s.source,
                local.strftime("%H:%M")
            )
        }
        None => format!("Marathon ({}): {what}, no end time", s.source),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn engine() -> (Engine, mpsc::Receiver<Status>) {
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let e = Engine::new(
            Holder::Cli,
            Box::new(move |s| {
                let _ = tx.lock().unwrap().send(s.clone());
            }),
        );
        (e, rx)
    }

    fn on(mode: Mode, until: Option<Timestamp>) -> Request {
        Request::On {
            mode,
            until,
            source: "test".into(),
        }
    }

    #[test]
    fn on_off_holds_and_releases() {
        let (e, rx) = engine();
        let s = e.handle(on(Mode::System, None)).unwrap();
        assert!(s.active);
        assert_eq!(s.mode, Some(Mode::System));
        assert!(e.lock().held.is_some());
        assert!(rx.recv().unwrap().active);

        let s = e.handle(Request::Off).unwrap();
        assert!(!s.active);
        assert!(e.lock().held.is_none());
        assert!(!rx.recv().unwrap().active);
    }

    #[test]
    fn deadline_thread_expires_session() {
        let (e, rx) = engine();
        let until = Timestamp::now()
            .checked_add(Duration::from_millis(300))
            .unwrap();
        e.handle(on(Mode::System, Some(until))).unwrap();
        assert!(rx.recv().unwrap().active);
        let ended = rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert!(!ended.active);
        assert!(e.lock().held.is_none());
    }

    #[test]
    fn replacing_session_keeps_one_assertion() {
        let (e, _rx) = engine();
        e.handle(on(Mode::Display, None)).unwrap();
        let first = e.lock().held.as_ref().unwrap().id();
        e.handle(on(Mode::System, None)).unwrap();
        let second = e.lock().held.as_ref().unwrap().id();
        assert_ne!(first, second);
        assert_eq!(e.status().mode, Some(Mode::System));
    }

    #[test]
    fn handover_stops_cli_holder() {
        let (e, _rx) = engine();
        e.handle(on(Mode::Display, None)).unwrap();
        let before = e.handle(Request::Handover).unwrap();
        assert!(before.active);
        assert!(!e.status().active);
    }

    #[test]
    fn names_assertions() {
        let s = Session {
            mode: Mode::System,
            started: Timestamp::now(),
            until: None,
            source: "cli".into(),
        };
        assert_eq!(
            assertion_name(&s),
            "Marathon (cli): system awake, no end time"
        );
    }
}
