//! The local IPC protocol: one JSON request line, one JSON reply line.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::{Keeper, Mode};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "lowercase")]
pub enum Request {
    On {
        mode: Mode,
        until: Option<Timestamp>,
        source: String,
    },
    Off,
    Status,
    /// Asks a headless holder to exit after replying, so the app can take over.
    Handover,
}

/// Which kind of process holds the assertion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Holder {
    App,
    Cli,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    pub active: bool,
    pub mode: Option<Mode>,
    pub started: Option<Timestamp>,
    pub until: Option<Timestamp>,
    pub remaining_secs: Option<u64>,
    pub source: Option<String>,
    pub holder: Holder,
    pub pid: u32,
}

impl Status {
    pub fn of(keeper: &Keeper, now: Timestamp, holder: Holder) -> Self {
        let s = keeper.session();
        Status {
            active: s.is_some(),
            mode: s.map(|s| s.mode),
            started: s.map(|s| s.started),
            until: s.and_then(|s| s.until),
            remaining_secs: s.and_then(|s| s.remaining(now)).map(|d| d.as_secs()),
            source: s.map(|s| s.source.clone()),
            holder,
            pid: std::process::id(),
        }
    }
}

/// A reply: the status after the request, or an error message.
pub type Reply = Result<Status, String>;

/// Encodes a message as one line of JSON, newline included.
pub fn to_line<T: Serialize>(msg: &T) -> String {
    let mut s = serde_json::to_string(msg).expect("protocol types always serialize");
    s.push('\n');
    s
}

/// Decodes one line of JSON.
pub fn from_line<T: for<'de> Deserialize<'de>>(line: &str) -> Result<T, String> {
    serde_json::from_str(line.trim()).map_err(|e| format!("bad message: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_wire_format() {
        let r = Request::On {
            mode: Mode::System,
            until: None,
            source: "cli".into(),
        };
        let line = to_line(&r);
        assert_eq!(
            line,
            "{\"cmd\":\"on\",\"mode\":\"system\",\"until\":null,\"source\":\"cli\"}\n"
        );
        assert_eq!(from_line::<Request>(&line).unwrap(), r);
        assert_eq!(
            from_line::<Request>(r#"{"cmd":"off"}"#).unwrap(),
            Request::Off
        );
        assert!(from_line::<Request>("{").is_err());
    }
}
