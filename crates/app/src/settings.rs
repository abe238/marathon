//! User settings in NSUserDefaults, and the login item.

use marathon_core::Mode;
use objc2::rc::Retained;
use objc2_foundation::{NSString, NSUserDefaults, ns_string};
use objc2_service_management::{SMAppService, SMAppServiceStatus};

/// Durations offered in the menus, in minutes; 0 means no end time.
pub const PRESETS: [u64; 8] = [0, 15, 30, 60, 120, 240, 480, 720];

const LET_SCREEN_SLEEP: &str = "letScreenSleep";
const ACTIVATE_AT_LAUNCH: &str = "activateAtLaunch";
const CLICK_MINUTES: &str = "clickMinutes";

pub fn preset_label(minutes: u64) -> String {
    match minutes {
        0 => "Until I Turn It Off".into(),
        m if m < 60 => format!("{m} Minutes"),
        60 => "1 Hour".into(),
        m if m % 60 == 0 => format!("{} Hours", m / 60),
        m => format!("{} h {} min", m / 60, m % 60),
    }
}

fn defaults() -> Retained<NSUserDefaults> {
    NSUserDefaults::standardUserDefaults()
}

fn get(key: &str) -> bool {
    defaults().boolForKey(&NSString::from_str(key))
}

fn flip(key: &str) {
    defaults().setBool_forKey(!get(key), &NSString::from_str(key));
}

pub fn let_screen_sleep() -> bool {
    get(LET_SCREEN_SLEEP)
}

pub fn flip_let_screen_sleep() {
    flip(LET_SCREEN_SLEEP);
}

pub fn activate_at_launch() -> bool {
    get(ACTIVATE_AT_LAUNCH)
}

pub fn flip_activate_at_launch() {
    flip(ACTIVATE_AT_LAUNCH);
}

pub fn mode() -> Mode {
    if let_screen_sleep() {
        Mode::System
    } else {
        Mode::Display
    }
}

/// How long a click on the icon keeps the Mac awake; 0 = no end time.
pub fn click_minutes() -> u64 {
    let m = defaults().integerForKey(&NSString::from_str(CLICK_MINUTES));
    u64::try_from(m)
        .ok()
        .filter(|m| PRESETS.contains(m))
        .unwrap_or(0)
}

pub fn set_click_minutes(minutes: u64) {
    let m = isize::try_from(minutes).unwrap_or(0);
    defaults().setInteger_forKey(m, &NSString::from_str(CLICK_MINUTES));
}

/// Whether this build carries a real signature (a team ID), not an
/// ad-hoc one.
fn signed_by_a_team() -> bool {
    use std::ffi::c_void;
    type CFTypeRef = *const c_void;
    #[link(name = "Security", kind = "framework")]
    unsafe extern "C" {
        fn SecCodeCopySelf(flags: u32, code: *mut CFTypeRef) -> i32;
        fn SecCodeCopySigningInformation(code: CFTypeRef, flags: u32, info: *mut CFTypeRef) -> i32;
        static kSecCodeInfoTeamIdentifier: CFTypeRef;
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFDictionaryGetValue(dict: CFTypeRef, key: CFTypeRef) -> CFTypeRef;
        fn CFRelease(cf: CFTypeRef);
    }
    const SIGNING_INFORMATION: u32 = 1 << 1;
    // SAFETY: each call gets valid out-pointers; what Copy returns is
    // released once, and the team ID is only checked for presence.
    unsafe {
        let mut code: CFTypeRef = std::ptr::null();
        if SecCodeCopySelf(0, &mut code) != 0 || code.is_null() {
            return false;
        }
        let mut info: CFTypeRef = std::ptr::null();
        let ok = SecCodeCopySigningInformation(code, SIGNING_INFORMATION, &mut info) == 0
            && !info.is_null();
        let team = ok && !CFDictionaryGetValue(info, kSecCodeInfoTeamIdentifier).is_null();
        if !info.is_null() {
            CFRelease(info);
        }
        CFRelease(code);
        team
    }
}

/// The service behind Open at Login. A signed build uses a launch agent,
/// so launchd also starts Marathon again if it crashes. An ad-hoc build
/// (built from source) uses a plain login item: macOS pins a launch agent
/// to the exact build it first saw, so after an update it would no longer
/// start at all.
fn login_service() -> Retained<SMAppService> {
    // SAFETY: plain class getters; the agent's plist ships in the bundle.
    unsafe {
        if signed_by_a_team() {
            SMAppService::agentServiceWithPlistName(ns_string!(
                "com.github.abe238.marathon.agent.plist"
            ))
        } else {
            SMAppService::mainAppService()
        }
    }
}

/// Keeps Open at Login on across builds that use the other service.
pub fn migrate_open_at_login() {
    // SAFETY: plain calls on the two login services.
    unsafe {
        let main = SMAppService::mainAppService();
        let agent = SMAppService::agentServiceWithPlistName(ns_string!(
            "com.github.abe238.marathon.agent.plist"
        ));
        let (want, other) = if signed_by_a_team() {
            (agent, main)
        } else {
            (main, agent)
        };
        if other.status() != SMAppServiceStatus::Enabled {
            return;
        }
        if want.status() != SMAppServiceStatus::Enabled
            && let Err(e) = want.registerAndReturnError()
        {
            eprintln!(
                "Marathon: can't move Open at Login: {}",
                e.localizedDescription()
            );
            return;
        }
        let _ = other.unregisterAndReturnError();
    }
}

/// On, or waiting for the user to approve it in System Settings.
pub fn open_at_login() -> bool {
    // SAFETY: a plain getter.
    let status = unsafe { login_service().status() };
    status == SMAppServiceStatus::Enabled || status == SMAppServiceStatus::RequiresApproval
}

/// Turns the login item on or off. If macOS wants the user to approve it,
/// opens the Login Items settings.
pub fn flip_open_at_login() {
    let service = login_service();
    // SAFETY: plain calls on the main app service.
    let result = unsafe {
        if open_at_login() {
            service.unregisterAndReturnError()
        } else {
            service.registerAndReturnError()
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
