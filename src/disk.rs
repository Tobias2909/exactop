//! Physical disks: traffic, how busy they are, and where they are mounted.
use crate::parse::{self, Bytes, Dev};
use crate::sensors::Gauges;
use crate::{Paths, Timed};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

#[derive(Clone, Debug)]
pub struct Disk {
    pub name: String,
    pub dev: Dev,
    pub model: Option<String>,
    pub size: u64,
    pub spins: bool,
    pub work: Option<Timed<Work>>,
    pub celsius: Option<f32>,
}

/// What a disk has done since the start.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Work {
    pub bytes: Bytes,
    /// Milliseconds in which at least one request was running.
    pub busy: u64,
    /// Milliseconds spent on telling an SSD which blocks are free.
    pub trim: u64,
    /// Milliseconds spent on making sure that written data is really stored.
    pub flush: u64,
}

/// Layers on top of real disks would count the same traffic twice.
fn is_physical(name: &str, dir: &Path) -> bool {
    !["loop", "ram", "zram", "dm-", "md", "sr", "fd"].iter().any(|p| name.starts_with(p))
        && parse::read_u64(dir.join("hidden")) != Some(1)
        && parse::read_u64(dir.join("size")).is_some_and(|s| s > 0)
}

pub fn read(paths: &Paths, gauges: &mut Gauges) -> Vec<Disk> {
    let mut disks: Vec<Disk> = fs::read_dir(paths.sys.join("block"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let dir = entry.path();
            if !is_physical(&name, &dir) {
                return None;
            }
            Some(Disk {
                dev: parse::dev(&parse::read(dir.join("dev"))?)?,
                model: parse::read_trim(dir.join("device/model")),
                size: parse::read_u64(dir.join("size"))? * 512,
                spins: parse::read_u64(dir.join("queue/rotational")) == Some(1),
                work: parse::read(dir.join("stat")).and_then(|t| counters(&t)).map(Timed::now),
                celsius: temperature(&dir.join("device"), gauges),
                name,
            })
        })
        .collect();
    disks.sort_by(|a, b| a.name.cmp(&b.name));
    disks
}

fn counters(stat: &str) -> Option<Work> {
    let n: Vec<u64> = stat.split_ascii_whitespace().filter_map(|w| w.parse().ok()).collect();
    // Old kernels do not have the last two.
    let or0 = |i: usize| n.get(i).copied().unwrap_or(0);
    let bytes = Bytes { read: n.get(2)? * 512, write: n.get(6)? * 512 };
    Some(Work { bytes, busy: *n.get(9)?, trim: or0(14), flush: or0(16) })
}

/// NVMe disks always have a sensor. SATA disks only if `drivetemp` is already loaded.
fn temperature(device: &Path, gauges: &mut Gauges) -> Option<f32> {
    let find = |dir: &Path| {
        let mut entries = fs::read_dir(dir).ok()?.flatten();
        entries.find(|e| e.file_name().to_string_lossy().trim_start_matches("hwmon").parse::<u32>().is_ok())
    };
    let hwmon = find(&device.join("hwmon")).or_else(|| find(device))?;
    Some(gauges.read(&hwmon.path().join("temp1_input"))? as f32 / 1000.0)
}

/// Mount points per physical disk, looking through partitions and encryption.
pub fn mounts(paths: &Paths) -> BTreeMap<String, Vec<String>> {
    let mut found: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let text = parse::read(paths.proc.join("self/mountinfo")).unwrap_or_default();
    for line in text.lines() {
        let Some((left, right)) = line.split_once(" - ") else { continue };
        let Some(point) = left.split(' ').nth(4) else { continue };
        let Some(source) = right.split(' ').nth(1).filter(|s| s.starts_with("/dev/")) else { continue };
        let Ok(real) = fs::canonicalize(source) else { continue };
        let Some(name) = real.file_name() else { continue };
        for disk in physical(paths, &name.to_string_lossy(), 0) {
            let points = found.entry(disk).or_default();
            let point = point.replace("\\040", " ");
            if !points.contains(&point) {
                points.push(point);
            }
        }
    }
    found.values_mut().for_each(|points| points.sort_by_key(|p| (p.len(), p.clone())));
    found
}

fn physical(paths: &Paths, name: &str, depth: u8) -> Vec<String> {
    let dir = paths.sys.join("class/block").join(name);
    let below: Vec<String> = fs::read_dir(dir.join("slaves"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    if !below.is_empty() && depth < 8 {
        return below.iter().flat_map(|n| physical(paths, n, depth + 1)).collect();
    }
    if dir.join("partition").exists() {
        let parent = fs::canonicalize(&dir).ok().and_then(|p| Some(p.parent()?.file_name()?.to_string_lossy().into_owned()));
        return parent.into_iter().collect();
    }
    vec![name.to_string()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sectors_become_bytes() {
        let bytes = Bytes { read: 4096, write: 8192 };
        let stat = "  100 0 8 5 200 0 16 7 0 1234 12 3 0 9 70 4 80";
        assert_eq!(counters(stat), Some(Work { bytes, busy: 1234, trim: 70, flush: 80 }));
        let old = "100 0 8 5 200 0 16 7 0 1234 12";
        assert_eq!(counters(old), Some(Work { bytes, busy: 1234, trim: 0, flush: 0 }));
        assert_eq!(counters("1 2 3"), None);
    }
}
