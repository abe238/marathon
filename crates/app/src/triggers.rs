//! What the sensors report now, for the rules engine.

use marathon_core::rules::{Rules, World};
use marathon_core::{TimeZone, Timestamp};
use objc2_app_kit::NSWorkspace;

/// A snapshot of the world. Each sensor is read only when a rule needs
/// it, and only the running apps a rule watches are kept. `ai_working` is
/// AI-aware mode's latest finding, which the app samples on its own clock.
pub fn world(rules: &Rules, ai_working: Option<String>) -> World {
    let running_apps = if rules.apps.is_empty() {
        Vec::new()
    } else {
        NSWorkspace::sharedWorkspace()
            .runningApplications()
            .iter()
            .flat_map(|app| [app.localizedName(), app.bundleIdentifier()])
            .flatten()
            .map(|s| s.to_string())
            .filter(|s| rules.watches_app(s))
            .collect()
    };
    let power = rules.watches_power().then(marathon_sensors::power);
    World {
        running_apps,
        on_ac_power: power.as_ref().is_some_and(|p| p.on_ac),
        battery: power.and_then(|p| p.battery_percent),
        external_display: rules.external_display && marathon_sensors::external_display(),
        ai_working,
        now: TimeZone::system().to_datetime(Timestamp::now()),
    }
}
