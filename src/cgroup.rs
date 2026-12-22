//! The cgroup tree. systemd puts every app and service into its own group, and the
//! kernel charges memory, CPU time and disk traffic to exactly one of them.
use crate::parse::{self, Bytes, Dev};
use crate::{Paths, Timed};
use std::fs;
use std::os::unix::fs::DirEntryExt;
use std::path::PathBuf;

#[derive(Clone, Debug, Default)]
pub struct GroupMem {
    /// Everything charged to the group, exact at the moment of reading. Only the RAM that zswap
    /// takes for its swapped memory is left out, because it is shown on its own like zram.
    pub current: u64,
    /// File contents the kernel can drop. May lag a little on small changes.
    pub cached: u64,
    pub swap: Option<u64>,
    /// RAM zswap takes for the swapped memory of the group.
    pub zswap: u64,
}

#[derive(Clone, Debug, Default)]
pub struct Group {
    /// Path below the root, "" for the root itself.
    pub path: String,
    /// Inode. A group that is deleted and created again gets a new one.
    pub id: u64,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
    pub pids: Vec<i32>,
    pub mem: Option<GroupMem>,
    /// CPU time in microseconds, including groups below and those already gone.
    pub cpu: Option<Timed<u64>>,
    pub io: Option<Timed<Vec<(Dev, Bytes)>>>,
}

fn root(paths: &Paths) -> PathBuf {
    paths.sys.join("fs/cgroup")
}

/// Lists all groups, parents before children, without any counters yet.
pub fn tree(paths: &Paths) -> Vec<Group> {
    let base = root(paths);
    let mut groups = vec![Group::default()];
    let mut next = 0;
    while next < groups.len() {
        let dir = base.join(groups[next].path.trim_start_matches('/'));
        groups[next].pids =
            parse::read(dir.join("cgroup.procs")).map(|t| t.lines().filter_map(|l| l.parse().ok()).collect()).unwrap_or_default();
        for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
            if !entry.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let path = format!("{}/{}", groups[next].path, entry.file_name().to_string_lossy());
            groups.push(Group { path, id: entry.ino(), parent: Some(next), ..Group::default() });
            let child = groups.len() - 1;
            groups[next].children.push(child);
        }
        next += 1;
    }
    groups
}

/// The counters are read in separate passes, so that values which are compared with
/// each other are read as close together as possible.
pub fn read_memory(paths: &Paths, groups: &mut [Group]) {
    let base = root(paths);
    for group in groups {
        let dir = base.join(group.path.trim_start_matches('/'));
        group.mem = (|| {
            let current = parse::read_u64(dir.join("memory.current"))?;
            let stat = parse::read(dir.join("memory.stat"))?;
            memory(current, &stat, parse::read_u64(dir.join("memory.swap.current")))
        })();
    }
}

fn memory(current: u64, stat: &str, swap: Option<u64>) -> Option<GroupMem> {
    let zswap = parse::value(stat, "zswap").unwrap_or(0);
    let current = current.saturating_sub(zswap);
    // "file" contains shared memory, which cannot be dropped.
    let cached = parse::value(stat, "file")?.saturating_sub(parse::value(stat, "shmem")?);
    Some(GroupMem { current, cached: cached.min(current), swap, zswap })
}

pub fn read_cpu(paths: &Paths, groups: &mut [Group]) {
    let base = root(paths);
    for group in groups {
        let text = parse::read(base.join(group.path.trim_start_matches('/')).join("cpu.stat"));
        group.cpu = text.and_then(|t| parse::value(&t, "usage_usec")).map(Timed::now);
    }
}

pub fn read_io(paths: &Paths, groups: &mut [Group]) {
    let base = root(paths);
    for group in groups {
        let text = parse::read(base.join(group.path.trim_start_matches('/')).join("io.stat"));
        group.io = text.map(|t| Timed::now(parse::io_stat(&t)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zswap_does_not_count_for_the_app() {
        let stat = "anon 500\nfile 300\nshmem 100\nzswap 150\nzswapped 450\n";
        let mem = memory(1000, stat, Some(600)).unwrap();
        assert_eq!((mem.current, mem.cached, mem.swap, mem.zswap), (850, 200, Some(600), 150));
        // Kernels without zswap do not have the lines.
        assert_eq!(memory(1000, "file 300\nshmem 100\n", None).unwrap().current, 1000);
    }
}
