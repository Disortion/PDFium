//! Memory budget: keep the whole process under 8 % of an 8 GB machine.
//!
//! Classroom boards are often 8 GB boxes shared with a browser and a screen
//! recorder, so the viewer promises a hard ceiling of 640 MB (8 % of 8 GB),
//! lower on machines with less RAM (8 % of whatever is installed).
//!
//! Everything here is cheap and allocation-free on the hot path:
//!
//! * [`process_rss`] / [`total_physical`] read the OS counters (Windows,
//!   Linux, Android; elsewhere they return `None` and the static budget in
//!   [`FALLBACK_TILE_BUDGET`] applies).
//! * [`ceiling`] turns those into the number of bytes we may use.
//! * [`tile_budget`] decides how much of that ceiling the tile cache may take,
//!   given what everything *else* (egui, pdfium, fonts) already costs.
//! * [`Governor`] polls at a low rate so the UI thread never waits on the OS.

/// 8 % of 8 GB: the promise this app makes on every machine.
pub const HARD_CAP_BYTES: u64 = 640 * 1_000_000;
/// Share of physical RAM we are willing to use on machines smaller than 8 GB.
pub const RAM_SHARE: f64 = 0.08;

const MIB: usize = 1024 * 1024;
/// The cache never shrinks below this: a 4K board needs ~40 visible tiles.
pub const MIN_TILE_BUDGET: usize = 48 * MIB;
/// More than this stops helping: tiles outside the prefetch band are waste.
pub const MAX_TILE_BUDGET: usize = 192 * MIB;
/// Used when the OS gives us no numbers (macOS dev builds).
pub const FALLBACK_TILE_BUDGET: usize = 64 * MIB;
/// What one *parked* (background) tab may keep: scroll back to it and the
/// last few pages are still cached, ready to re-upload as textures, while a
/// dozen open tabs together still cost less than one active document's
/// budget (see `Viewer::pause`).
pub const BACKGROUND_TILE_BUDGET: usize = 6 * MIB;

/// Fraction of the ceiling at which we start shrinking caches.
pub const SOFT_LIMIT: f64 = 0.85;
/// Fraction of the ceiling at which we drop everything we can.
pub const PANIC_LIMIT: f64 = 0.95;

/// Bytes the process may use: the hard cap, or 8 % of installed RAM when
/// that is smaller.
pub fn ceiling(total_physical: Option<u64>) -> u64 {
    match total_physical {
        Some(total) if total > 0 => HARD_CAP_BYTES.min((total as f64 * RAM_SHARE) as u64),
        _ => HARD_CAP_BYTES,
    }
}

/// How many bytes of decoded tiles the cache may hold right now.
///
/// `rss_without_cache` is the resident size minus what the tile cache itself
/// holds, i.e. the cost of everything we cannot evict.
pub fn tile_budget(ceiling: u64, rss_without_cache: u64) -> usize {
    let soft = (ceiling as f64 * SOFT_LIMIT) as u64;
    let headroom = soft.saturating_sub(rss_without_cache) as usize;
    headroom.clamp(MIN_TILE_BUDGET, MAX_TILE_BUDGET)
}

/// What the governor wants done after a measurement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pressure {
    /// Comfortably under the ceiling.
    Ok,
    /// Over the soft limit: shrink the cache to its new budget.
    Soft,
    /// Close to the ceiling: drop caches down to the minimum.
    Panic,
}

pub fn pressure(ceiling: u64, rss: u64) -> Pressure {
    if rss as f64 >= ceiling as f64 * PANIC_LIMIT {
        Pressure::Panic
    } else if rss as f64 >= ceiling as f64 * SOFT_LIMIT {
        Pressure::Soft
    } else {
        Pressure::Ok
    }
}

/// A reading taken by [`Governor::poll`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reading {
    pub rss: u64,
    pub ceiling: u64,
    pub budget: usize,
    pub pressure: Pressure,
}

/// Polls the OS at most every `interval` seconds.
pub struct Governor {
    ceiling: u64,
    interval: f64,
    last_poll: f64,
    pub last: Option<Reading>,
}

impl Governor {
    pub fn new() -> Self {
        Self {
            ceiling: ceiling(total_physical()),
            interval: 0.5,
            last_poll: f64::NEG_INFINITY,
            last: None,
        }
    }

    pub fn ceiling(&self) -> u64 {
        self.ceiling
    }

    /// `now` is any monotonically increasing clock in seconds (egui's
    /// `input.time`); `cache_bytes` is what the tile cache holds right now.
    /// Returns a fresh reading when one was taken this call.
    pub fn poll(&mut self, now: f64, cache_bytes: usize) -> Option<Reading> {
        if now - self.last_poll < self.interval {
            return None;
        }
        self.last_poll = now;
        let rss = process_rss()?;
        let other = rss.saturating_sub(cache_bytes as u64);
        let reading = Reading {
            rss,
            ceiling: self.ceiling,
            budget: tile_budget(self.ceiling, other),
            pressure: pressure(self.ceiling, rss),
        };
        self.last = Some(reading);
        Some(reading)
    }
}

impl Default for Governor {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------------------
// OS counters
// ---------------------------------------------------------------------------

/// Resident set size of this process, in bytes.
#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn process_rss() -> Option<u64> {
    // VmRSS is reported in kB regardless of the kernel's page size.
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    parse_kb_field(&status, "VmRSS:")
}

/// Installed physical memory, in bytes.
#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn total_physical() -> Option<u64> {
    let info = std::fs::read_to_string("/proc/meminfo").ok()?;
    parse_kb_field(&info, "MemTotal:")
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn parse_kb_field(text: &str, key: &str) -> Option<u64> {
    let line = text.lines().find(|l| l.starts_with(key))?;
    let kb: u64 = line[key.len()..].split_whitespace().next()?.parse().ok()?;
    Some(kb * 1024)
}

#[cfg(target_os = "windows")]
mod win {
    // Declared by hand so no extra `windows` crate features are needed.
    // K32GetProcessMemoryInfo lives in kernel32.dll (Windows 7+).
    #[repr(C)]
    pub struct ProcessMemoryCounters {
        pub cb: u32,
        pub page_fault_count: u32,
        pub peak_working_set_size: usize,
        pub working_set_size: usize,
        pub quota_peak_paged_pool_usage: usize,
        pub quota_paged_pool_usage: usize,
        pub quota_peak_non_paged_pool_usage: usize,
        pub quota_non_paged_pool_usage: usize,
        pub pagefile_usage: usize,
        pub peak_pagefile_usage: usize,
    }

    #[repr(C)]
    pub struct MemoryStatusEx {
        pub length: u32,
        pub memory_load: u32,
        pub total_phys: u64,
        pub avail_phys: u64,
        pub total_page_file: u64,
        pub avail_page_file: u64,
        pub total_virtual: u64,
        pub avail_virtual: u64,
        pub avail_extended_virtual: u64,
    }

    #[link(name = "kernel32")]
    extern "system" {
        pub fn GetCurrentProcess() -> isize;
        pub fn K32GetProcessMemoryInfo(
            process: isize,
            counters: *mut ProcessMemoryCounters,
            cb: u32,
        ) -> i32;
        pub fn GlobalMemoryStatusEx(buffer: *mut MemoryStatusEx) -> i32;
    }
}

#[cfg(target_os = "windows")]
pub fn process_rss() -> Option<u64> {
    // SAFETY: plain FFI into kernel32 with correctly sized, zeroed structs.
    unsafe {
        let mut c: win::ProcessMemoryCounters = std::mem::zeroed();
        c.cb = std::mem::size_of::<win::ProcessMemoryCounters>() as u32;
        let ok = win::K32GetProcessMemoryInfo(win::GetCurrentProcess(), &mut c, c.cb);
        (ok != 0).then_some(c.working_set_size as u64)
    }
}

#[cfg(target_os = "windows")]
pub fn total_physical() -> Option<u64> {
    // SAFETY: as above.
    unsafe {
        let mut m: win::MemoryStatusEx = std::mem::zeroed();
        m.length = std::mem::size_of::<win::MemoryStatusEx>() as u32;
        (win::GlobalMemoryStatusEx(&mut m) != 0).then_some(m.total_phys)
    }
}

#[cfg(not(any(target_os = "linux", target_os = "android", target_os = "windows")))]
pub fn process_rss() -> Option<u64> {
    None
}

#[cfg(not(any(target_os = "linux", target_os = "android", target_os = "windows")))]
pub fn total_physical() -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1_000_000_000;

    #[test]
    fn ceiling_is_eight_percent_of_eight_gb_at_most() {
        assert_eq!(ceiling(Some(8 * GB)), 640_000_000);
        assert_eq!(
            ceiling(Some(16 * GB)),
            HARD_CAP_BYTES,
            "never above the cap"
        );
        assert_eq!(ceiling(Some(32 * GB)), HARD_CAP_BYTES);
        assert_eq!(ceiling(Some(4 * GB)), 320_000_000, "8 % of a 4 GB board");
        assert_eq!(ceiling(None), HARD_CAP_BYTES);
    }

    #[test]
    fn tile_budget_shrinks_as_everything_else_grows() {
        let c = ceiling(Some(8 * GB));
        let roomy = tile_budget(c, 120 * 1_000_000);
        let tight = tile_budget(c, 480 * 1_000_000);
        let squeezed = tile_budget(c, 600 * 1_000_000);
        assert_eq!(roomy, MAX_TILE_BUDGET);
        assert!(tight < roomy);
        assert_eq!(
            squeezed, MIN_TILE_BUDGET,
            "floor keeps a 4K screen paintable"
        );
    }

    #[test]
    fn pressure_levels_follow_the_limits() {
        let c = 640_000_000;
        assert_eq!(pressure(c, 300_000_000), Pressure::Ok);
        assert_eq!(pressure(c, 560_000_000), Pressure::Soft);
        assert_eq!(pressure(c, 620_000_000), Pressure::Panic);
    }

    #[test]
    fn governor_rate_limits_its_polling() {
        let mut g = Governor::new();
        let first = g.poll(10.0, 0);
        let again = g.poll(10.1, 0);
        assert!(
            again.is_none(),
            "second poll inside the interval is skipped"
        );
        if first.is_some() {
            assert!(g.poll(10.6, 0).is_some());
        }
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[test]
    fn linux_counters_are_plausible() {
        let rss = process_rss().expect("VmRSS");
        let total = total_physical().expect("MemTotal");
        assert!(rss > 1_000_000 && rss < total);
        assert_eq!(
            parse_kb_field("MemTotal:  8000000 kB\n", "MemTotal:"),
            Some(8_192_000_000)
        );
    }
}
