//! The saved triggers, `rules.json` in the support directory.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use marathon_core::rules::Rules;

use crate::ipc::support_dir;

pub fn rules_path() -> PathBuf {
    support_dir().join("rules.json")
}

/// The rules saved at `path`; none if the file is missing or unreadable.
pub fn load(path: &Path) -> Rules {
    fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// Saves the rules to `path`, replacing the file in one step.
pub fn save(path: &Path, rules: &Rules) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    fs::write(
        &tmp,
        serde_json::to_vec_pretty(rules).map_err(io::Error::other)?,
    )?;
    fs::rename(tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_missing_file() {
        let dir = std::env::temp_dir().join(format!("marathon-store-{}", std::process::id()));
        let path = dir.join("rules.json");
        assert_eq!(load(&path), Rules::default());
        let rules = Rules {
            apps: vec!["Zoom".into()],
            on_ac_power: true,
            ..Rules::default()
        };
        save(&path, &rules).unwrap();
        assert_eq!(load(&path), rules);
        fs::write(&path, "not json").unwrap();
        assert_eq!(load(&path), Rules::default());
        fs::remove_dir_all(dir).unwrap();
    }
}
