//! Process and GPU activity for AI-aware mode: which known AI tools are
//! running, the CPU time each has used (with everything it started), and
//! how busy the GPU is. Read on demand; nothing here polls by itself.

use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void};
use std::time::Duration;

use marathon_core::ai::{self, Seen};

use crate::{CFTypeRef, Owned, number};

const PROC_PIDTBSDINFO: c_int = 3;
const RUSAGE_INFO_V2: c_int = 2;
const CLOCK_MONOTONIC: c_int = 6;
const CTL_KERN: c_int = 1;
const KERN_PROCARGS2: c_int = 49;

#[repr(C)]
struct BsdInfo {
    flags: u32,
    status: u32,
    xstatus: u32,
    pid: u32,
    ppid: u32,
    ids: [u32; 7],
    comm: [c_char; 16],
    name: [c_char; 32],
    rest: [u32; 6],
    start: [u64; 2],
}

/// `rusage_info_v2`: CPU times in Mach ticks, the process's own and
/// those of children it has reaped.
#[repr(C)]
struct Rusage {
    uuid: [u8; 16],
    user_time: u64,
    system_time: u64,
    counters: [u64; 8],
    child_user_time: u64,
    child_system_time: u64,
    rest: [u64; 6],
}

#[repr(C)]
#[derive(Default)]
struct Timebase {
    numer: u32,
    denom: u32,
}

unsafe extern "C" {
    fn mach_host_self() -> u32;
    fn host_statistics(host: u32, flavor: c_int, info: *mut u32, count: *mut u32) -> c_int;
    fn proc_listallpids(buffer: *mut c_void, size: c_int) -> c_int;
    fn proc_pidinfo(pid: c_int, flavor: c_int, arg: u64, buffer: *mut c_void, size: c_int)
    -> c_int;
    fn sysctl(
        name: *mut c_int,
        namelen: u32,
        oldp: *mut c_void,
        oldlenp: *mut usize,
        newp: *mut c_void,
        newlen: usize,
    ) -> c_int;
    fn mach_timebase_info(info: *mut Timebase) -> c_int;
    fn proc_pid_rusage(pid: c_int, flavor: c_int, buffer: *mut c_void) -> c_int;
    fn clock_gettime_nsec_np(clock: c_int) -> u64;
}

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOServiceMatching(name: *const c_char) -> CFTypeRef;
    fn IOServiceGetMatchingServices(port: u32, matching: CFTypeRef, iter: *mut u32) -> c_int;
    fn IOIteratorNext(iter: u32) -> u32;
    fn IOObjectRelease(object: u32) -> c_int;
    fn IORegistryEntryCreateCFProperty(
        entry: u32,
        key: CFTypeRef,
        alloc: CFTypeRef,
        options: u32,
    ) -> CFTypeRef;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFDictionaryGetValue(dict: CFTypeRef, key: CFTypeRef) -> CFTypeRef;
}

/// Fills a C struct from `proc_pidinfo`, or `None` if the process is gone
/// or not ours to read.
fn pidinfo<T>(pid: u32, flavor: c_int) -> Option<T> {
    let mut out = std::mem::MaybeUninit::<T>::zeroed();
    let size = size_of::<T>() as c_int;
    // SAFETY: the buffer is `size` bytes; the kernel writes at most that.
    let n = unsafe { proc_pidinfo(pid as c_int, flavor, 0, out.as_mut_ptr().cast(), size) };
    // SAFETY: a full-size reply initialized the plain-data struct.
    (n == size).then(|| unsafe { out.assume_init() })
}

fn pids() -> Vec<u32> {
    // SAFETY: a null buffer asks for the count only.
    let n = unsafe { proc_listallpids(std::ptr::null_mut(), 0) }.max(0) as usize;
    let mut pids = vec![0u32; n + 64];
    let bytes = (pids.len() * 4) as c_int;
    // SAFETY: the buffer holds `bytes` bytes of pids.
    let n = unsafe { proc_listallpids(pids.as_mut_ptr().cast(), bytes) }.max(0) as usize;
    pids.truncate(n);
    pids
}

fn text(chars: &[c_char]) -> String {
    let bytes: Vec<u8> = chars
        .iter()
        .take_while(|&&c| c != 0)
        .map(|&c| c as u8)
        .collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

/// The first few arguments of `pid`, from `KERN_PROCARGS2`.
fn args(pid: u32) -> Vec<String> {
    let mut mib = [CTL_KERN, KERN_PROCARGS2, pid as c_int];
    let mut buf = vec![0u8; 64 * 1024];
    let mut len = buf.len();
    // SAFETY: `mib` names a 3-level query, and `buf` holds `len` bytes.
    let err = unsafe {
        sysctl(
            mib.as_mut_ptr(),
            3,
            buf.as_mut_ptr().cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    if err != 0 || len < 4 {
        return Vec::new();
    }
    // Layout: argc (i32), the executable path, NUL padding, then argv.
    let argc = i32::from_ne_bytes([buf[0], buf[1], buf[2], buf[3]]).max(0) as usize;
    let mut rest = &buf[4..len];
    let path_end = rest.iter().position(|&b| b == 0).unwrap_or(rest.len());
    rest = &rest[path_end..];
    let start = rest.iter().position(|&b| b != 0).unwrap_or(rest.len());
    rest = &rest[start..];
    rest.split(|&b| b == 0)
        .take(argc.min(6))
        .map(|a| String::from_utf8_lossy(a).into_owned())
        .collect()
}

/// The host port, looked up once: each `mach_host_self` call adds a
/// reference to it that is never given back.
fn host_port() -> u32 {
    static PORT: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    // SAFETY: no arguments; returns the task's send right to the host.
    *PORT.get_or_init(|| unsafe { mach_host_self() })
}

/// Everything one AI-aware sample needs: the AI tools running, the GPU
/// use in percent and the Mac's CPU ticks.
pub fn look() -> (Vec<ai::Seen>, Option<u8>, Option<ai::CpuTicks>) {
    (ai_processes(), gpu_utilization(), cpu_ticks())
}

/// The whole Mac's CPU ticks so far (all cores), from the kernel's load
/// counters: user, system, idle and nice.
pub fn cpu_ticks() -> Option<ai::CpuTicks> {
    const HOST_CPU_LOAD_INFO: c_int = 3;
    let mut ticks = [0u32; 4];
    let mut count = 4u32;
    // SAFETY: `ticks` holds `count` integers, as the flavor needs.
    let err = unsafe {
        host_statistics(
            host_port(),
            HOST_CPU_LOAD_INFO,
            ticks.as_mut_ptr(),
            &mut count,
        )
    };
    if err != 0 {
        return None;
    }
    let [user, system, idle, nice] = ticks.map(u64::from);
    Some(ai::CpuTicks {
        busy: user + system + nice,
        total: user + system + idle + nice,
    })
}

/// A clock for AI-aware mode's grace period that keeps counting while
/// the Mac sleeps, unlike `Instant`.
pub fn now() -> Duration {
    // SAFETY: a plain clock read.
    Duration::from_nanos(unsafe { clock_gettime_nsec_np(CLOCK_MONOTONIC) })
}

/// CPU time of `pid` and the children it has reaped, or zero if it is
/// gone or not ours to read.
fn cpu_time(pid: u32, timebase: &Timebase) -> Duration {
    let mut out = std::mem::MaybeUninit::<Rusage>::zeroed();
    // SAFETY: the buffer is a full `rusage_info_v2`.
    if unsafe { proc_pid_rusage(pid as c_int, RUSAGE_INFO_V2, out.as_mut_ptr().cast()) } != 0 {
        return Duration::ZERO;
    }
    // SAFETY: the call succeeded and filled the plain-data struct.
    let r = unsafe { out.assume_init() };
    let ticks = [
        r.user_time,
        r.system_time,
        r.child_user_time,
        r.child_system_time,
    ]
    .iter()
    .map(|&t| u128::from(t))
    .sum::<u128>();
    let nanos = ticks * u128::from(timebase.numer) / u128::from(timebase.denom.max(1));
    Duration::from_nanos(u64::try_from(nanos).unwrap_or(u64::MAX))
}

/// Known AI tools running now. Each counts its own CPU time plus that of
/// every process below it, except what runs under another AI tool (the
/// `claude` command inside the Claude app counts for itself).
pub fn ai_processes() -> Vec<Seen> {
    let infos: Vec<BsdInfo> = pids()
        .into_iter()
        .filter_map(|pid| pidinfo::<BsdInfo>(pid, PROC_PIDTBSDINFO))
        .collect();
    let parent: HashMap<u32, u32> = infos.iter().map(|i| (i.pid, i.ppid)).collect();
    let tools: HashMap<u32, &'static ai::Tool> = infos
        .iter()
        .filter_map(|i| {
            let name = match text(&i.name) {
                n if n.is_empty() => text(&i.comm),
                n => n,
            };
            let interpreter = ai::INTERPRETERS
                .iter()
                .any(|p| name.to_lowercase().starts_with(p));
            let args = if interpreter || ai::is_version(&name) {
                args(i.pid)
            } else {
                Vec::new()
            };
            ai::identify(&name, &args).map(|t| (i.pid, t))
        })
        .collect();
    // The nearest tool at or above each process, if any. A desktop app
    // owns only itself.
    let owner = |mut pid: u32| {
        for depth in 0..64 {
            if let Some(tool) = tools.get(&pid) {
                return (depth == 0 || tool.kind != ai::Kind::App).then_some(pid);
            }
            match parent.get(&pid) {
                Some(&p) if p != pid && p > 1 => pid = p,
                _ => break,
            }
        }
        None
    };
    let mut timebase = Timebase::default();
    // SAFETY: a valid out pointer.
    unsafe { mach_timebase_info(&mut timebase) };
    let mut procs: HashMap<u32, Vec<(u32, Duration)>> = HashMap::new();
    for i in &infos {
        if let Some(r) = owner(i.pid) {
            procs
                .entry(r)
                .or_default()
                .push((i.pid, cpu_time(i.pid, &timebase)));
        }
    }
    let mut seen: Vec<Seen> = procs
        .into_iter()
        .map(|(pid, procs)| Seen {
            pid,
            tool: tools[&pid],
            procs,
        })
        .collect();
    seen.sort_by_key(|s| s.pid);
    seen
}

/// The busiest GPU's "Device Utilization %", if the driver reports it.
pub fn gpu_utilization() -> Option<u8> {
    let (stats_key, util_key) = (
        Owned::string("PerformanceStatistics")?,
        Owned::string("Device Utilization %")?,
    );
    let mut iter = 0u32;
    // SAFETY: the matching dictionary is consumed by the call; `iter` is a
    // valid out pointer.
    let err = unsafe {
        IOServiceGetMatchingServices(0, IOServiceMatching(c"IOAccelerator".as_ptr()), &mut iter)
    };
    if err != 0 {
        return None;
    }
    let mut best: Option<i32> = None;
    loop {
        // SAFETY: `iter` is a live iterator; each entry is released below.
        let entry = unsafe { IOIteratorNext(iter) };
        if entry == 0 {
            break;
        }
        // SAFETY: `entry` is live; the property is owned by us.
        let stats = Owned::new(unsafe {
            IORegistryEntryCreateCFProperty(entry, stats_key.0, std::ptr::null(), 0)
        });
        if let Some(stats) = stats {
            // SAFETY: `stats` is a live dictionary; the value is not owned.
            let v = unsafe { number(CFDictionaryGetValue(stats.0, util_key.0)) };
            best = best.max(v);
        }
        // SAFETY: we own this entry.
        unsafe { IOObjectRelease(entry) };
    }
    // SAFETY: we own the iterator.
    unsafe { IOObjectRelease(iter) };
    best.and_then(|v| u8::try_from(v.clamp(0, 100)).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn struct_sizes_match_the_kernel() {
        assert_eq!(size_of::<BsdInfo>(), 136);
        assert_eq!(size_of::<Rusage>(), 160);
    }

    #[test]
    fn reads_our_own_process() {
        let me = std::process::id();
        let info = pidinfo::<BsdInfo>(me, PROC_PIDTBSDINFO).expect("our own info");
        assert_eq!(info.pid, me);
        assert!(!args(me).is_empty());
        let mut tb = Timebase::default();
        // SAFETY: a valid out pointer.
        unsafe { mach_timebase_info(&mut tb) };
        // Burn about 300 ms of CPU and check the reading tracks it.
        let before = cpu_time(me, &tb);
        let start = std::time::Instant::now();
        let mut x = 0u64;
        while start.elapsed() < Duration::from_millis(300) {
            x = std::hint::black_box(x.wrapping_mul(31).wrapping_add(7));
        }
        let used = cpu_time(me, &tb) - before;
        assert!(
            used > Duration::from_millis(150) && used < Duration::from_secs(2),
            "{used:?}"
        );
        assert!(now() > Duration::ZERO);
        let t = cpu_ticks().expect("CPU ticks");
        assert!(t.busy > 0 && t.total > t.busy);
    }

    #[test]
    fn gpu_reading_is_a_percentage_or_absent() {
        assert!(gpu_utilization().is_none_or(|g| g <= 100));
    }
}
