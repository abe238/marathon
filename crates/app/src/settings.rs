//! User settings in NSUserDefaults, and the login item.

use marathon_core::Mode;
use objc2_foundation::{NSUserDefaults, ns_string};
use objc2_service_management::{SMAppService, SMAppServiceStatus};

/// Durations offered in the menus, in minutes; 0 means no end time.
pub const PRESETS: [u64; 8] = [0, 15, 30, 60, 120, 240, 480, 720];

pub fn preset_label(minutes: u64) -> String {
    match minutes {
        0 => "Until I Turn It Off".into(),
        m if m < 60 => format!("{m} Minutes"),
        60 => "1 Hour".into(),
        m if m % 60 == 0 => format!("{} Hours", m / 60),
        m => format!("{} h {} min", m / 60, m % 60),
    }
}

pub struct Settings;

impl Settings {
    fn defaults() -> objc2::rc::Retained<NSUserDefaults> {
        NSUserDefaults::standardUserDefaults()
    }

    pub fn let_screen_sleep() -> bool {
        Self::defaults().boolForKey(ns_string!("letScreenSleep"))
    }

    pub fn set_let_screen_sleep(on: bool) {
        Self::defaults().setBool_forKey(on, ns_string!("letScreenSleep"));
    }

    pub fn mode() -> Mode {
        if Self::let_screen_sleep() {
            Mode::System
        } else {
            Mode::Display
        }
    }

    /// How long a click on the icon keeps the Mac awake; 0 = no end time.
    pub fn click_minutes() -> u64 {
        let m = Self::defaults().integerForKey(ns_string!("clickMinutes"));
        u64::try_from(m)
            .ok()
            .filter(|m| PRESETS.contains(m))
            .unwrap_or(0)
    }

    pub fn set_click_minutes(minutes: u64) {
        let m = isize::try_from(minutes).unwrap_or(0);
        Self::defaults().setInteger_forKey(m, ns_string!("clickMinutes"));
    }

    pub fn activate_at_launch() -> bool {
        Self::defaults().boolForKey(ns_string!("activateAtLaunch"))
    }

    pub fn set_activate_at_launch(on: bool) {
        Self::defaults().setBool_forKey(on, ns_string!("activateAtLaunch"));
    }
}

fn login_service() -> objc2::rc::Retained<SMAppService> {
    // SAFETY: a plain class getter.
    unsafe { SMAppService::mainAppService() }
}

pub fn open_at_login() -> bool {
    // SAFETY: a plain getter.
    unsafe { login_service().status() == SMAppServiceStatus::Enabled }
}

/// Turns the login item on or off. If macOS wants the user to approve it,
/// opens the Login Items settings.
pub fn set_open_at_login(on: bool) {
    let service = login_service();
    // SAFETY: plain calls on the main app service.
    let result = unsafe {
        if on {
            service.registerAndReturnError()
        } else {
            service.unregisterAndReturnError()
        }
    };
    if let Err(e) = result {
        eprintln!(
            "Marathon: can't change Open at Login: {}",
            e.localizedDescription()
        );
    }
    // SAFETY: plain getter and a call that opens System Settings.
    unsafe {
        if service.status() == SMAppServiceStatus::RequiresApproval {
            SMAppService::openSystemSettingsLoginItems();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels() {
        assert_eq!(preset_label(0), "Until I Turn It Off");
        assert_eq!(preset_label(15), "15 Minutes");
        assert_eq!(preset_label(60), "1 Hour");
        assert_eq!(preset_label(480), "8 Hours");
    }
}
