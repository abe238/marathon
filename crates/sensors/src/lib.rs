//! What Marathon's triggers watch: the power source, the battery charge,
//! external displays, and (in `activity`) AI tools at work. Power and
//! display changes arrive as callbacks on the main run loop.

#![cfg(target_os = "macos")]

use std::ffi::c_void;

pub mod activity;

type CFTypeRef = *const c_void;
type CFIndex = isize;

const K_CF_NUMBER_SINT32: CFIndex = 3;
const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFRunLoopCommonModes: CFTypeRef;
    fn CFRelease(cf: CFTypeRef);
    fn CFEqual(a: CFTypeRef, b: CFTypeRef) -> u8;
    fn CFArrayGetCount(array: CFTypeRef) -> CFIndex;
    fn CFArrayGetValueAtIndex(array: CFTypeRef, idx: CFIndex) -> CFTypeRef;
    fn CFDictionaryGetValue(dict: CFTypeRef, key: CFTypeRef) -> CFTypeRef;
    fn CFNumberGetValue(number: CFTypeRef, kind: CFIndex, out: *mut c_void) -> u8;
    fn CFStringCreateWithBytes(
        alloc: CFTypeRef,
        bytes: *const u8,
        len: CFIndex,
        encoding: u32,
        external: u8,
    ) -> CFTypeRef;
    fn CFRunLoopGetMain() -> CFTypeRef;
    fn CFRunLoopAddSource(run_loop: CFTypeRef, source: CFTypeRef, mode: CFTypeRef);
}

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOPSCopyPowerSourcesInfo() -> CFTypeRef;
    fn IOPSGetProvidingPowerSourceType(snapshot: CFTypeRef) -> CFTypeRef;
    fn IOPSCopyPowerSourcesList(blob: CFTypeRef) -> CFTypeRef;
    fn IOPSGetPowerSourceDescription(blob: CFTypeRef, source: CFTypeRef) -> CFTypeRef;
    fn IOPSNotificationCreateRunLoopSource(
        callback: extern "C" fn(*mut c_void),
        context: *mut c_void,
    ) -> CFTypeRef;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGGetOnlineDisplayList(max: u32, displays: *mut u32, count: *mut u32) -> i32;
    fn CGDisplayIsBuiltin(display: u32) -> u32;
    fn CGDisplayRegisterReconfigurationCallback(
        callback: extern "C" fn(u32, u32, *mut c_void),
        user_info: *mut c_void,
    ) -> i32;
}

/// An owned CF object, released on drop.
struct Owned(CFTypeRef);

impl Owned {
    fn new(r: CFTypeRef) -> Option<Owned> {
        (!r.is_null()).then_some(Owned(r))
    }

    fn string(s: &str) -> Option<Owned> {
        // SAFETY: `s` is valid UTF-8 for its length; CF copies the bytes.
        Owned::new(unsafe {
            CFStringCreateWithBytes(
                std::ptr::null(),
                s.as_ptr(),
                s.len() as CFIndex,
                K_CF_STRING_ENCODING_UTF8,
                0,
            )
        })
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: we own exactly one reference.
        unsafe { CFRelease(self.0) }
    }
}

/// Where power comes from, and the battery charge if there is a battery.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Power {
    pub on_ac: bool,
    pub battery_percent: Option<u8>,
}

/// Reads the current power source and battery charge.
pub fn power() -> Power {
    let mut p = Power {
        on_ac: true,
        battery_percent: None,
    };
    // SAFETY: a plain copy of the power source snapshot; owned by us.
    let Some(info) = Owned::new(unsafe { IOPSCopyPowerSourcesInfo() }) else {
        return p;
    };
    // SAFETY: `info` is a live snapshot; the returned string is not owned.
    let providing = unsafe { IOPSGetProvidingPowerSourceType(info.0) };
    if let Some(battery) = Owned::string("Battery Power")
        && !providing.is_null()
    {
        // SAFETY: both are live CF objects.
        p.on_ac = unsafe { CFEqual(providing, battery.0) } == 0;
    }
    // SAFETY: `info` is live; the list is owned by us.
    let Some(list) = Owned::new(unsafe { IOPSCopyPowerSourcesList(info.0) }) else {
        return p;
    };
    let (Some(cur_key), Some(max_key)) = (
        Owned::string("Current Capacity"),
        Owned::string("Max Capacity"),
    ) else {
        return p;
    };
    // SAFETY: `list` is a live CFArray; descriptions and values are not
    // owned, and live as long as `info`.
    unsafe {
        for i in 0..CFArrayGetCount(list.0) {
            let desc = IOPSGetPowerSourceDescription(info.0, CFArrayGetValueAtIndex(list.0, i));
            if desc.is_null() {
                continue;
            }
            let (Some(cur), Some(max)) = (
                number(CFDictionaryGetValue(desc, cur_key.0)),
                number(CFDictionaryGetValue(desc, max_key.0)),
            ) else {
                continue;
            };
            if max > 0 {
                p.battery_percent = u8::try_from((cur * 100 / max).clamp(0, 100)).ok();
                break;
            }
        }
    }
    p
}

/// Reads a CFNumber as i32.
///
/// # Safety
/// `n` must be null or a live CFNumber.
unsafe fn number(n: CFTypeRef) -> Option<i32> {
    if n.is_null() {
        return None;
    }
    let mut v = 0i32;
    // SAFETY: `n` is a live CFNumber and `v` a valid out pointer.
    let ok = unsafe { CFNumberGetValue(n, K_CF_NUMBER_SINT32, (&raw mut v).cast()) };
    (ok != 0).then_some(v)
}

/// Whether any active display is not the built-in one.
pub fn external_display() -> bool {
    let mut ids = [0u32; 16];
    let mut count = 0u32;
    // SAFETY: the buffer holds 16 ids and `count` is a valid out pointer.
    let err = unsafe { CGGetOnlineDisplayList(16, ids.as_mut_ptr(), &mut count) };
    if err != 0 {
        return false;
    }
    ids[..count.min(16) as usize]
        .iter()
        // SAFETY: a plain query on a display id the system just gave us.
        .any(|&id| unsafe { CGDisplayIsBuiltin(id) } == 0)
}

/// Calls the `fn()` a watcher was registered with.
fn call(context: *mut c_void) {
    // SAFETY: every context is the `fn()` passed to a `watch_*` function.
    let f: fn() = unsafe { std::mem::transmute::<*mut c_void, fn()>(context) };
    f();
}

extern "C" fn power_changed(context: *mut c_void) {
    call(context);
}

/// Set on the callback sent before a reconfiguration; a second one follows.
const BEGIN_CONFIGURATION: u32 = 1;

extern "C" fn displays_changed(_display: u32, flags: u32, context: *mut c_void) {
    if flags & BEGIN_CONFIGURATION == 0 {
        call(context);
    }
}

/// Calls `f` on the main run loop whenever the power source or battery
/// charge changes. Call once, from the main thread.
pub fn watch_power(f: fn()) {
    // SAFETY: the callback and context stay valid forever (a fn pointer);
    // the source is added to the main run loop and intentionally kept.
    unsafe {
        let source = IOPSNotificationCreateRunLoopSource(power_changed, f as *mut c_void);
        if !source.is_null() {
            // Common modes, so it also fires while a menu is open.
            CFRunLoopAddSource(CFRunLoopGetMain(), source, kCFRunLoopCommonModes);
        }
    }
}

/// Calls `f` whenever displays are connected, removed or reconfigured.
/// Call once, from the main thread.
pub fn watch_displays(f: fn()) {
    // SAFETY: the callback and context stay valid forever (a fn pointer).
    unsafe {
        CGDisplayRegisterReconfigurationCallback(displays_changed, f as *mut c_void);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_power_like_pmset() {
        let p = power();
        let out = std::process::Command::new("pmset")
            .args(["-g", "batt"])
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert_eq!(p.on_ac, !text.contains("'Battery Power'"), "{text}");
        if let Some(pct) = p.battery_percent {
            assert!(text.contains(&format!("{pct}%")), "{pct} vs {text}");
        }
    }

    #[test]
    fn display_query_runs() {
        // Only checks that the call works; the answer depends on the desk.
        let _ = external_display();
    }
}
