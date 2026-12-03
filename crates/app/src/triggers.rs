//! Reading the world for the rules engine, and storing the rules.

use std::fs;
use std::io;
use std::path::PathBuf;

use marathon_core::rules::{Rules, World};
use marathon_core::{TimeZone, Timestamp};
use marathon_engine::ipc::support_dir;
use objc2_app_kit::NSWorkspace;

fn path() -> PathBuf {
    support_dir().join("rules.json")
}

/// The saved rules; none if the file is missing or unreadable.
pub fn load() -> Rules {
    fs::read(path())
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// Saves the rules, replacing the file in one step.
pub fn save(rules: &Rules) -> io::Result<()> {
    let path = path();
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

/// What the sensors report now. Running apps are read only when a rule
/// needs them.
pub fn world(rules: &Rules) -> World {
    let power = marathon_sensors::power();
    let running_apps = if rules.apps.is_empty() {
        Vec::new()
    } else {
        NSWorkspace::sharedWorkspace()
            .runningApplications()
            .iter()
            .flat_map(|app| [app.localizedName(), app.bundleIdentifier()])
            .flatten()
            .map(|s| s.to_string())
            .collect()
    };
    World {
        running_apps,
        on_ac_power: power.on_ac,
        battery: power.battery_percent,
        external_display: rules.external_display && marathon_sensors::external_display(),
        now: TimeZone::system().to_datetime(Timestamp::now()),
    }
}
