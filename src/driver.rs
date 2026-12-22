//! RAM that NVIDIA's driver takes for the programs that use the graphics card.
//!
//! The kernel only sees that this memory is gone. A program can reach most of it, so it is in
//! the list of what the program has mapped. The rest, and all of programs whose list is not
//! readable, stays unassigned. AMD's driver tells the kernel, see `MemInfo::graphics`.
use crate::{Paths, parse};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Reading the lists of 17 programs takes about 20 ms, so each one is read this often.
const AGE: Duration = Duration::from_secs(5);

#[derive(Default)]
pub struct DriverRam {
    known: HashMap<i32, (Instant, u64)>,
}

impl DriverRam {
    /// The sum for these programs in bytes.
    pub fn read(&mut self, paths: &Paths, pids: impl Iterator<Item = i32>) -> u64 {
        let new = pids.map(|pid| {
            let fresh = self.known.get(&pid).filter(|k| k.0.elapsed() < AGE).copied();
            (pid, fresh.unwrap_or_else(|| (Instant::now(), mapped(paths, pid))))
        });
        self.known = new.collect();
        self.known.values().map(|k| k.1).sum()
    }
}

fn mapped(paths: &Paths, pid: i32) -> u64 {
    let list = parse::read(paths.proc.join(format!("{pid}/maps"))).unwrap_or_default();
    let size = |line: &str| {
        let (from, to) = line.split(' ').next()?.split_once('-')?;
        u64::from_str_radix(to, 16).ok()?.checked_sub(u64::from_str_radix(from, 16).ok()?)
    };
    list.lines().filter(|l| l.ends_with("/dev/nvidiactl")).filter_map(size).sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{env, fs};

    #[test]
    fn mapped_driver_memory_is_added_up() {
        let folder = env::temp_dir().join(format!("exactop-driver-{}", std::process::id()));
        let paths = Paths { proc: folder.clone(), sys: folder.clone() };
        fs::create_dir_all(folder.join("7")).unwrap();
        let line = |from: u32, to: u32, what: &str| format!("{from:x}-{to:x} rw-s 00000000 00:06 1100      {what}\n");
        let list = line(0x1000, 0x5000, "/dev/nvidiactl")
            + &line(0x5000, 0x9000, "/dev/nvidia0")
            + &line(0x9000, 0xa000, "/dev/nvidiactl")
            + &line(0xa000, 0xf000, "");
        fs::write(folder.join("7/maps"), list).unwrap();
        let mut driver = DriverRam::default();
        let sum = driver.read(&paths, [7, 8].into_iter());
        let gone = driver.read(&paths, [8].into_iter());
        fs::remove_dir_all(&folder).unwrap();
        assert_eq!((sum, gone), (0x5000, 0));
    }
}
