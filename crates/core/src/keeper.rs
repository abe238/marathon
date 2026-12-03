//! The session state machine. It never reads the clock itself: callers pass
//! `now`, so expiry (including after the Mac slept past a deadline) is
//! fully testable.

use std::time::Duration;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

/// What to keep awake.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Keep the display on, which also keeps the system awake.
    #[default]
    Display,
    /// Keep the system awake but let the display sleep.
    System,
}

impl Mode {
    /// The IOKit assertion type that implements this mode.
    pub fn assertion_type(self) -> &'static str {
        match self {
            Mode::Display => "PreventUserIdleDisplaySleep",
            Mode::System => "PreventUserIdleSystemSleep",
        }
    }
}

/// One keep-awake request: from when, until when, and who asked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    pub mode: Mode,
    pub started: Timestamp,
    /// Wall-clock end, or `None` for no end time.
    pub until: Option<Timestamp>,
    /// Who asked, e.g. "menu" or "cli"; shown in the assertion name.
    pub source: String,
}

impl Session {
    pub fn remaining(&self, now: Timestamp) -> Option<Duration> {
        self.until
            .map(|u| Duration::try_from(u.duration_since(now)).unwrap_or(Duration::ZERO))
    }

    pub fn is_expired(&self, now: Timestamp) -> bool {
        self.until.is_some_and(|u| u <= now)
    }
}

/// Holds at most one session. Every method that may change state returns
/// whether it did, so the caller knows when to update the assertion and UI.
#[derive(Debug, Default)]
pub struct Keeper {
    session: Option<Session>,
}

impl Keeper {
    pub fn session(&self) -> Option<&Session> {
        self.session.as_ref()
    }

    /// The mode whose assertion should be held right now, if any.
    pub fn wanted(&self) -> Option<Mode> {
        self.session.as_ref().map(|s| s.mode)
    }

    /// Starts or replaces the session. A session already expired at `now`
    /// is ignored.
    pub fn start(&mut self, session: Session, now: Timestamp) -> bool {
        if session.is_expired(now) {
            return self.stop();
        }
        let changed = self.session.as_ref() != Some(&session);
        self.session = Some(session);
        changed
    }

    pub fn stop(&mut self) -> bool {
        self.session.take().is_some()
    }

    /// Ends the session if its deadline has passed.
    pub fn tick(&mut self, now: Timestamp) -> bool {
        if self.session.as_ref().is_some_and(|s| s.is_expired(now)) {
            self.session = None;
            true
        } else {
            false
        }
    }

    /// How long until `tick` could next change anything; `None` means only
    /// an explicit start or stop can.
    pub fn next_deadline_in(&self, now: Timestamp) -> Option<Duration> {
        self.session.as_ref().and_then(|s| s.remaining(now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ts(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    fn session(until: Option<&str>) -> Session {
        Session {
            mode: Mode::Display,
            started: ts("2026-12-03T10:00:00Z"),
            until: until.map(ts),
            source: "test".into(),
        }
    }

    #[test]
    fn start_stop() {
        let now = ts("2026-12-03T10:00:00Z");
        let mut k = Keeper::default();
        assert_eq!(k.wanted(), None);
        assert!(k.start(session(None), now));
        assert!(!k.start(session(None), now), "same session is no change");
        assert_eq!(k.wanted(), Some(Mode::Display));
        assert!(k.stop());
        assert!(!k.stop());
        assert_eq!(k.wanted(), None);
    }

    #[test]
    fn expires_at_deadline() {
        let mut k = Keeper::default();
        k.start(
            session(Some("2026-12-03T11:00:00Z")),
            ts("2026-12-03T10:00:00Z"),
        );
        assert_eq!(
            k.next_deadline_in(ts("2026-12-03T10:30:00Z")),
            Some(Duration::from_secs(1800))
        );
        assert!(!k.tick(ts("2026-12-03T10:59:59Z")));
        assert!(k.tick(ts("2026-12-03T11:00:00Z")));
        assert_eq!(k.wanted(), None);
    }

    #[test]
    fn sleeping_past_deadline_expires_on_first_tick() {
        let mut k = Keeper::default();
        k.start(
            session(Some("2026-12-03T11:00:00Z")),
            ts("2026-12-03T10:00:00Z"),
        );
        // The Mac slept from 10:30 to 14:00; the first check after waking ends it.
        assert!(k.tick(ts("2026-12-03T14:00:00Z")));
        assert_eq!(k.session(), None);
    }

    #[test]
    fn expired_session_never_starts() {
        let mut k = Keeper::default();
        assert!(!k.start(
            session(Some("2026-12-03T09:00:00Z")),
            ts("2026-12-03T10:00:00Z")
        ));
        assert_eq!(k.wanted(), None);
    }

    #[test]
    fn remaining_never_negative() {
        let s = session(Some("2026-12-03T11:00:00Z"));
        assert_eq!(
            s.remaining(ts("2026-12-03T12:00:00Z")),
            Some(Duration::ZERO)
        );
        assert_eq!(session(None).remaining(ts("2026-12-03T12:00:00Z")), None);
    }
}
