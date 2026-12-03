//! A safe RAII wrapper around one IOKit power assertion.
//!
//! The assertion lives exactly as long as the [`Assertion`] value. If the
//! process dies, macOS releases it on its own, so a crash can never leave
//! the Mac stuck awake.

#![cfg(target_os = "macos")]

use std::ffi::c_void;
use std::io;

type CFStringRef = *const c_void;
type IOReturn = i32;

const K_IOPM_ASSERTION_LEVEL_ON: u32 = 255;
const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
const K_IO_RETURN_SUCCESS: IOReturn = 0;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFStringCreateWithBytes(
        alloc: *const c_void,
        bytes: *const u8,
        len: isize,
        encoding: u32,
        is_external: u8,
    ) -> CFStringRef;
    fn CFRelease(cf: *const c_void);
}

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOPMAssertionCreateWithName(
        assertion_type: CFStringRef,
        level: u32,
        name: CFStringRef,
        id: *mut u32,
    ) -> IOReturn;
    fn IOPMAssertionRelease(id: u32) -> IOReturn;
}

/// An owned CFString, released on drop.
struct CfString(CFStringRef);

impl CfString {
    fn new(s: &str) -> io::Result<Self> {
        let len = isize::try_from(s.len()).map_err(io::Error::other)?;
        // SAFETY: `s` is valid UTF-8 for `len` bytes; CF copies the bytes,
        // and a null allocator means the default allocator.
        let r = unsafe {
            CFStringCreateWithBytes(
                std::ptr::null(),
                s.as_ptr(),
                len,
                K_CF_STRING_ENCODING_UTF8,
                0,
            )
        };
        if r.is_null() {
            Err(io::Error::other("CFStringCreateWithBytes failed"))
        } else {
            Ok(CfString(r))
        }
    }
}

impl Drop for CfString {
    fn drop(&mut self) {
        // SAFETY: we own exactly one reference, created in `new`.
        unsafe { CFRelease(self.0) }
    }
}

/// A held power assertion. Dropping it releases the assertion.
#[derive(Debug)]
pub struct Assertion {
    id: u32,
}

impl Assertion {
    /// Creates an assertion of `kind` (an IOKit assertion type such as
    /// `PreventUserIdleDisplaySleep`) named `name`, as shown by
    /// `pmset -g assertions`.
    pub fn new(kind: &str, name: &str) -> io::Result<Self> {
        let kind = CfString::new(kind)?;
        let name = CfString::new(name)?;
        let mut id = 0u32;
        // SAFETY: both strings are live CFStrings and `id` is a valid out pointer.
        let rc = unsafe {
            IOPMAssertionCreateWithName(kind.0, K_IOPM_ASSERTION_LEVEL_ON, name.0, &mut id)
        };
        if rc == K_IO_RETURN_SUCCESS {
            Ok(Assertion { id })
        } else {
            Err(io::Error::other(format!(
                "IOPMAssertionCreateWithName failed: 0x{rc:08x}"
            )))
        }
    }

    /// The IOKit assertion id.
    pub fn id(&self) -> u32 {
        self.id
    }
}

impl Drop for Assertion {
    fn drop(&mut self) {
        // SAFETY: `id` came from a successful create and is released once.
        unsafe {
            IOPMAssertionRelease(self.id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn our_assertions() -> String {
        let out = Command::new("pmset")
            .args(["-g", "assertions"])
            .output()
            .unwrap();
        let pid = format!("pid {}(", std::process::id());
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter(|l| l.contains(&pid))
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn create_shows_in_pmset_and_drop_releases() {
        let name = format!("marathon-test-{}", std::process::id());
        let a = Assertion::new("PreventUserIdleSystemSleep", &name).unwrap();
        assert!(a.id() != 0);
        let held = our_assertions();
        assert!(held.contains("PreventUserIdleSystemSleep"), "{held}");
        assert!(held.contains(&name), "{held}");
        drop(a);
        assert!(!our_assertions().contains(&name));
    }

    #[test]
    fn bad_type_is_an_error() {
        assert!(Assertion::new("NotARealAssertionType", "x").is_err());
    }
}
