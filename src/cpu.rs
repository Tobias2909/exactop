//! Load per thread, clock speed, and which threads share a core.
use crate::parse;
use crate::{Paths, Timed};
use std::fs;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Ticks {
    pub busy: u64,
    pub total: u64,
}

#[derive(Clone, Debug)]
pub struct Thread {
    pub cpu: u32,
    /// The lowest thread number on the same core, which names the core.
    pub core: u32,
    pub ticks: Ticks,
    pub mhz: Option<u32>,
}

pub fn ticks(stat: &str) -> Vec<(u32, Ticks)> {
    stat.lines()
        .filter_map(|line| {
            let mut words = line.split_ascii_whitespace();
            let cpu = words.next()?.strip_prefix("cpu")?.parse().ok()?;
            // user nice system idle iowait irq softirq steal. Guest time is part of user.
            let t: Vec<u64> = words.take(8).filter_map(|w| w.parse().ok()).collect();
            let total = t.iter().sum();
            Some((cpu, Ticks { busy: total - t.get(3)? - t.get(4)?, total }))
        })
        .collect()
}

pub fn read(paths: &Paths) -> Vec<Thread> {
    let stat = parse::read(paths.proc.join("stat")).unwrap_or_default();
    ticks(&stat)
        .into_iter()
        .map(|(cpu, ticks)| {
            let dir = paths.sys.join(format!("devices/system/cpu/cpu{cpu}"));
            let first = |list: String| list.split([',', '-']).next()?.trim().parse().ok();
            Thread {
                cpu,
                core: parse::read(dir.join("topology/thread_siblings_list")).and_then(first).unwrap_or(cpu),
                ticks,
                mhz: parse::read_u64(dir.join("cpufreq/scaling_cur_freq")).map(|khz| (khz / 1000) as u32),
            }
        })
        .collect()
}

/// Energy used by all processor packages in microjoules, and where the counter wraps.
#[derive(Clone, Copy, Debug)]
pub struct Energy {
    pub used: u64,
    pub wraps_at: u64,
}

pub fn energy(paths: &Paths) -> Option<Timed<Energy>> {
    let mut sum = Energy { used: 0, wraps_at: 0 };
    for entry in fs::read_dir(paths.sys.join("class/powercap")).ok()?.flatten() {
        let dir = entry.path();
        if parse::read_trim(dir.join("name")).is_some_and(|n| n.starts_with("package-")) {
            sum.used += parse::read_u64(dir.join("energy_uj"))?;
            sum.wraps_at += parse::read_u64(dir.join("max_energy_range_uj")).unwrap_or(0);
        }
    }
    (sum.used > 0).then(|| Timed::now(sum))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waiting_for_disks_is_not_load_and_guests_count_once() {
        let text = "cpu  1 1 1 1 1 1 1 1 1 1\ncpu3 100 10 50 700 40 5 5 0 90 0\nintr 5\n";
        assert_eq!(ticks(text), vec![(3, Ticks { busy: 170, total: 910 })]);
    }
}
