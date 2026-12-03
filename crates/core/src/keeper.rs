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
    /// Keep the screen on, which also keeps the Mac awake.
    #[default]
    Display,
    /// Keep the Mac awake but let the screen turn off (`-s`).
    System,
}

impl Mode {
    /// Plain words for what this mode keeps awake.
    pub fn describe(self) -> &'static str {
        match self {
            Mode::Display => "Mac and screen stay awake",
            Mode::System => "Mac stays awake, screen may turn off",
        }
    }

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

/// A trigger currently keeping the Mac awake.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleHold {
    pub mode: Mode,
    /// Why, e.g. "Xcode is running".
    pub reason: String,
}

/// Holds at most one session plus at most one trigger hold. Every method
/// that may change state returns whether it did, so the caller knows when
/// to update the assertion and UI.
///
/// Turning off while a trigger holds pauses that trigger until its reason
/// changes, so "off" always means off.
#[derive(Debug, Clone, Default)]
pub struct Keeper {
    session: Option<Session>,
    rule: Option<RuleHold>,
    paused: Option<String>,
}

impl Keeper {
    pub fn session(&self) -> Option<&Session> {
        self.session.as_ref()
    }

    pub fn rule(&self) -> Option<&RuleHold> {
        self.rule.as_ref()
    }

    /// The reason of a trigger the user turned off, while it still applies.
    pub fn paused(&self) -> Option<&str> {
        self.paused.as_deref()
    }

    /// The mode to hold an assertion for, if any. The screen stays on if
    /// either the session or the trigger asks for it.
    pub fn wanted(&self) -> Option<Mode> {
        let modes = [
            self.session.as_ref().map(|s| s.mode),
            self.rule.as_ref().map(|r| r.mode),
        ];
        if modes.contains(&Some(Mode::Display)) {
            Some(Mode::Display)
        } else {
            modes.into_iter().flatten().next()
        }
    }

    /// Applies the latest trigger verdict: `Some` to hold, `None` for none.
    pub fn set_rule(&mut self, rule: Option<RuleHold>) -> bool {
        let reason = rule.as_ref().map(|r| r.reason.as_str());
        if reason != self.paused.as_deref() {
            self.paused = None;
        }
        let rule = rule.filter(|_| self.paused.is_none());
        let changed = self.rule != rule;
        self.rule = rule;
        changed
    }

    /// Starts or replaces the session. A session already expired at `now`
    /// is ignored and leaves the current one running.
    pub fn start(&mut self, session: Session, now: Timestamp) -> bool {
        if session.is_expired(now) {
            return false;
        }
        let changed = self.session.as_ref() != Some(&session);
        self.session = Some(session);
        changed
    }

    /// Ends the session and pauses any trigger hold.
    pub fn stop(&mut self) -> bool {
        let had_rule = match self.rule.take() {
            Some(r) => {
                self.paused = Some(r.reason);
                true
            }
            None => false,
        };
        self.session.take().is_some() | had_rule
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
            k.session().unwrap().remaining(ts("2026-12-03T10:30:00Z")),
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

    fn hold(reason: &str, mode: Mode) -> Option<RuleHold> {
        Some(RuleHold {
            mode,
            reason: reason.into(),
        })
    }

    #[test]
    fn trigger_holds_and_releases() {
        let mut k = Keeper::default();
        assert!(k.set_rule(hold("Xcode is running", Mode::System)));
        assert_eq!(k.wanted(), Some(Mode::System));
        assert!(!k.set_rule(hold("Xcode is running", Mode::System)));
        assert!(k.set_rule(None));
        assert_eq!(k.wanted(), None);
    }

    #[test]
    fn display_wins_when_session_and_trigger_differ() {
        let mut k = Keeper::default();
        k.set_rule(hold("on the power adapter", Mode::System));
        k.start(session(None), ts("2026-12-03T10:00:00Z"));
        assert_eq!(k.wanted(), Some(Mode::Display));
    }

    #[test]
    fn off_pauses_trigger_until_its_reason_changes() {
        let mut k = Keeper::default();
        k.set_rule(hold("Xcode is running", Mode::System));
        assert!(k.stop());
        assert_eq!(k.wanted(), None);
        assert_eq!(k.paused(), Some("Xcode is running"));
        // The same trigger reported again stays paused.
        assert!(!k.set_rule(hold("Xcode is running", Mode::System)));
        assert_eq!(k.wanted(), None);
        // Once it stops applying, the pause is forgotten...
        k.set_rule(None);
        assert_eq!(k.paused(), None);
        // ...so next time it holds again.
        assert!(k.set_rule(hold("Xcode is running", Mode::System)));
        // A different trigger is not paused.
        k.stop();
        assert!(k.set_rule(hold("on the power adapter", Mode::System)));
    }

    #[test]
    fn expired_request_leaves_current_session() {
        let now = ts("2026-12-03T10:00:00Z");
        let mut k = Keeper::default();
        k.start(session(None), now);
        assert!(!k.start(session(Some("2026-12-03T09:00:00Z")), now));
        assert_eq!(k.session(), Some(&session(None)));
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
