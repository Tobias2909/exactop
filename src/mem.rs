//! Splits the whole RAM into parts that add up to its total.
use crate::Paths;
use crate::parse;
use std::fs;

/// System wide values, all in bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MemInfo {
    pub total: u64,
    pub free: u64,
    /// File contents that can be dropped, without shared memory.
    pub cached: u64,
    pub anon: u64,
    pub shared: u64,
    /// Swapped pages that are also still in RAM.
    pub swap_cached: u64,
    /// Anonymous, shared and swap cache pages as the kernel lists them.
    pub anon_lists: u64,
    /// Slab, kernel stacks, page tables, per-CPU data and other kernel allocations.
    pub kernel: u64,
    /// Free pages each CPU keeps at hand. The kernel does not count them as free.
    pub reserve: u64,
    pub huge: u64,
    /// What graphics drivers report, among them AMD's. NVIDIA's does not.
    pub graphics: u64,
    /// RAM used by compressed memory: zram and zswap.
    pub compressed: u64,
    pub zram: u64,
    pub zswap: u64,
    /// How much swapped memory zswap holds, before it was compressed. It also counts as swap.
    pub zswapped: u64,
    pub swap_total: u64,
    pub swap_free: u64,
}

impl MemInfo {
    pub fn read(paths: &Paths) -> Option<Self> {
        let zram = zram(paths);
        let vmstat = parse::read(paths.proc.join("vmstat")).unwrap_or_default();
        let info = Self::parse(&parse::read(paths.proc.join("meminfo"))?, &vmstat, zram)?;
        let zones = parse::read(paths.proc.join("zoneinfo")).unwrap_or_default();
        Some(MemInfo { reserve: reserve(&zones), ..info })
    }

    pub fn parse(meminfo: &str, vmstat: &str, zram: u64) -> Option<Self> {
        let get = |key| parse::value(meminfo, key);
        let or0 = |key| get(key).unwrap_or(0);
        let shared = or0("Shmem");
        let zswap = or0("Zswap");
        let compressed = parse::value(vmstat, "nr_zspages").map_or(0, |pages| pages * 4096).max(zram + zswap);
        Some(MemInfo {
            total: get("MemTotal")?,
            free: get("MemFree")?,
            cached: (get("Cached")? + or0("Buffers")).saturating_sub(shared),
            anon: get("AnonPages")?,
            shared,
            swap_cached: or0("SwapCached"),
            anon_lists: or0("Active(anon)") + or0("Inactive(anon)"),
            // Kernel stacks are part of VmallocUsed.
            kernel: ["Slab", "PageTables", "SecPageTables", "Percpu"].iter().map(|k| or0(k)).sum::<u64>()
                + or0("VmallocUsed").max(or0("KernelStack")),
            reserve: 0,
            huge: or0("Hugetlb"),
            graphics: or0("GPUActive") + or0("GPUReclaim"),
            compressed,
            zram,
            zswap,
            zswapped: or0("Zswapped"),
            swap_total: or0("SwapTotal"),
            swap_free: or0("SwapFree"),
        })
    }
}

fn reserve(zoneinfo: &str) -> u64 {
    zoneinfo.lines().filter_map(|l| l.trim_start().strip_prefix("count:")?.trim().parse::<u64>().ok()).sum::<u64>() * 4096
}

fn zram(paths: &Paths) -> u64 {
    fs::read_dir(paths.sys.join("block"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("zram"))
        .filter_map(|e| parse::read(e.path().join("mm_stat"))?.split_ascii_whitespace().nth(2)?.parse::<u64>().ok())
        .sum()
}

/// `used + cached + free` is always exactly `total`, and `apps + zram + zswap + huge +
/// kernel + graphics + unassigned` is always exactly `used`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Memory {
    pub total: u64,
    pub free: u64,
    pub cached: u64,
    pub used: u64,
    /// Sum of all apps, including what closed apps left behind.
    pub apps: u64,
    pub zram: u64,
    pub zswap: u64,
    pub huge: u64,
    pub kernel: u64,
    /// RAM that graphics drivers take for programs.
    pub graphics: u64,
    /// Whether that is only the part of it that can be seen, or that has no other owner.
    pub graphics_guessed: bool,
    /// RAM the kernel gives no owner for, usually allocated by drivers.
    pub unassigned: u64,
    pub cached_by_apps: u64,
    pub swap_total: u64,
    pub swap_used: u64,
    /// The part of `swap_used` that zswap holds in RAM. The rest is on a disk or in zram.
    pub zswapped: u64,
}

/// `driver` is what a graphics driver took without telling the kernel.
pub fn balance(info: &MemInfo, apps: u64, cached_by_apps: u64, driver: u64) -> Memory {
    let cached = info.cached.min(info.total.saturating_sub(info.free));
    let used = info.total.saturating_sub(info.free + cached);
    // Pages in the swap cache that no app maps any more are only on the kernel's lists.
    let unmapped = info.anon_lists.saturating_sub(info.anon + info.shared).min(info.swap_cached);
    let named = info.anon + info.shared + unmapped + info.kernel + info.reserve + info.compressed + info.huge;
    let nobody = used.saturating_sub(named);
    let graphics = (info.graphics + driver).min(nobody);
    // Less than the last digit on the screen is only the time between two readings.
    let cut = info.graphics + driver > nobody + (5 << 20);
    let fixed = info.zram + info.zswap + info.huge + nobody;
    // Reading takes a few milliseconds, in which apps can grow past the total read before.
    let apps = apps.min(used.saturating_sub(fixed));
    Memory {
        total: info.total,
        free: info.free,
        cached,
        used,
        apps,
        zram: info.zram.min(used),
        zswap: info.zswap.min(used),
        huge: info.huge,
        kernel: used.saturating_sub(fixed + apps),
        graphics,
        graphics_guessed: driver > 0 || cut,
        unassigned: nobody - graphics,
        cached_by_apps: cached_by_apps.min(cached),
        swap_total: info.swap_total,
        swap_used: info.swap_total.saturating_sub(info.swap_free),
        zswapped: info.zswapped.min(info.swap_total.saturating_sub(info.swap_free)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info() -> MemInfo {
        MemInfo {
            total: 1000,
            free: 100,
            cached: 300,
            anon: 250,
            shared: 20,
            swap_cached: 15,
            anon_lists: 280,
            kernel: 50,
            reserve: 10,
            huge: 0,
            graphics: 0,
            compressed: 90,
            zram: 90,
            zswap: 0,
            zswapped: 0,
            swap_total: 500,
            swap_free: 200,
        }
    }

    #[test]
    fn everything_adds_up() {
        let m = balance(&info(), 300, 280, 0);
        assert_eq!(m.used + m.cached + m.free, m.total);
        assert_eq!(m.apps + m.zram + m.huge + m.kernel + m.unassigned, m.used);
        // 250 + 20 + 10 (swap cache no app maps) + 60 + 90 = 430 of 600 are named.
        assert_eq!(m.unassigned, 170);
        assert_eq!(m.apps, 300);
        assert_eq!(m.kernel, 40);
        assert_eq!(m.swap_used, 300);
    }

    #[test]
    fn zswap_has_a_part_of_its_own() {
        let m = balance(&MemInfo { zram: 0, zswap: 80, zswapped: 200, ..info() }, 300, 280, 0);
        // The 10 its pool wastes belong to the kernel.
        assert_eq!((m.zswap, m.apps, m.kernel, m.unassigned), (80, 300, 50, 170));
        assert_eq!(m.apps + m.zram + m.zswap + m.huge + m.kernel + m.unassigned, m.used);
        assert_eq!((m.swap_used, m.zswapped), (300, 200));
        let text = "MemTotal: 100 kB\nMemFree: 1 kB\nCached: 5 kB\nAnonPages: 7 kB\nZswap: 3 kB\nZswapped: 9 kB\n";
        let m = MemInfo::parse(text, "nr_zspages 1\n", 2048).unwrap();
        assert_eq!((m.zswap, m.zswapped, m.compressed), (3 * 1024, 9 * 1024, 5 * 1024));
    }

    #[test]
    fn still_adds_up_when_apps_grow_while_reading() {
        let m = balance(&info(), 5000, 5000, 50);
        assert_eq!(m.apps + m.zram + m.huge + m.kernel + m.graphics + m.unassigned, m.used);
        assert_eq!(m.cached_by_apps, m.cached);
    }

    #[test]
    fn graphics_drivers_only_take_from_what_has_no_owner() {
        // What NVIDIA's driver does not say is a guess, what others report is not.
        let nvidia = balance(&info(), 300, 280, 60);
        assert_eq!((nvidia.graphics, nvidia.unassigned, nvidia.graphics_guessed), (60, 110, true));
        let amd = balance(&MemInfo { graphics: 70, ..info() }, 300, 280, 0);
        assert_eq!((amd.graphics, amd.unassigned, amd.graphics_guessed), (70, 100, false));
        // A driver can report more than is left without an owner. The rest is counted elsewhere.
        let gib = |parts: u64| parts << 27;
        let large = MemInfo { total: gib(16), free: gib(2), cached: gib(6), graphics: gib(5), ..MemInfo::default() };
        assert!(!balance(&large, 0, 0, 0).graphics_guessed);
        let more = balance(&MemInfo { graphics: gib(9), ..large }, 0, 0, 0);
        assert_eq!((more.graphics, more.unassigned, more.graphics_guessed), (gib(8), 0, true));
        let most = balance(&info(), 300, 280, 9000);
        assert_eq!((most.graphics, most.unassigned, most.apps), (170, 0, 300));
        let text = "MemTotal: 100 kB\nMemFree: 1 kB\nCached: 5 kB\nAnonPages: 7 kB\nGPUActive: 3 kB\nGPUReclaim: 2 kB\n";
        assert_eq!(MemInfo::parse(text, "", 0).unwrap().graphics, 5 * 1024);
    }

    #[test]
    fn free_pages_of_each_cpu_are_counted() {
        let zones = "Node 0, zone Normal\n  pagesets\n    cpu: 0\n              count:    3\n              high:     9\n    cpu: 1\n              count:    2\n";
        assert_eq!(reserve(zones), 5 * 4096);
    }

    #[test]
    fn shared_memory_is_not_cache() {
        let text = "MemTotal: 100 kB\nMemFree: 10 kB\nCached: 50 kB\nBuffers: 5 kB\nShmem: 20 kB\nAnonPages: 7 kB\n";
        let m = MemInfo::parse(text, "nr_zspages 2\n", 0).unwrap();
        assert_eq!(m.cached, 35 * 1024);
        assert_eq!(m.compressed, 8192);
        assert!(MemInfo::parse("MemTotal: 1 kB\n", "", 0).is_none());
    }
}
