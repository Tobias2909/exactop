//! Collects system data for exactop.
//!
//! Two rules shape this code: every total is split completely, and a value that
//! could not be read is `None`, never an old number.
pub mod amd;
pub mod apps;
pub mod canvas;
pub mod cgroup;
pub mod collect;
pub mod config;
pub mod cpu;
pub mod disk;
pub mod driver;
pub mod frame;
pub mod gpu;
pub mod history;
pub mod mem;
pub mod net;
pub mod parse;
pub mod print;
pub mod process;
pub mod sample;
pub mod sensors;
pub mod term;
pub mod theme;
pub mod ui;

use std::path::PathBuf;
use std::time::Instant;

/// Where the kernel's files live. Tests point this at a made-up tree.
#[derive(Clone, Debug)]
pub struct Paths {
    pub proc: PathBuf,
    pub sys: PathBuf,
}

impl Default for Paths {
    fn default() -> Self {
        Paths { proc: "/proc".into(), sys: "/sys".into() }
    }
}

/// A counter together with the moment it was read. Rates use the time between two
/// reads of the same file, so a slow scan does not distort them.
#[derive(Clone, Copy, Debug)]
pub struct Timed<T> {
    pub at: Instant,
    pub value: T,
}

impl<T> Timed<T> {
    pub fn now(value: T) -> Self {
        Timed { at: Instant::now(), value }
    }
}
