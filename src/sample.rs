//! One reading of all counters.
use crate::apps::{self, Kind, Names};
use crate::cgroup::{self, Group};
use crate::cpu::{self, Energy, Thread};
use crate::disk::{self, Disk};
use crate::gpu::{Gpu, Nvml};
use crate::mem::MemInfo;
use crate::sensors::{self, Fan, Gauges, Temperature};
use crate::{Paths, Timed};
use std::collections::HashSet;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq)]
pub struct AppName {
    /// Equal for all groups of the same app.
    pub key: String,
    pub name: String,
    pub kind: Kind,
}

#[derive(Clone, Debug)]
pub struct Sample {
    pub at: Instant,
    /// How long the reading took.
    pub took: Duration,
    pub mem: Option<MemInfo>,
    pub groups: Vec<Group>,
    /// The app each group belongs to. `None` for groups that only hold other groups.
    pub apps: Vec<Option<AppName>>,
    pub threads: Vec<Thread>,
    pub energy: Option<Timed<Energy>>,
    pub disks: Vec<Disk>,
    pub temperatures: Vec<Temperature>,
    pub fans: Vec<Fan>,
    pub gpus: Vec<Gpu>,
}

pub struct Sampler {
    pub paths: Paths,
    names: Names,
    nvml: Option<Nvml>,
    gauges: Gauges,
    /// Fans that turned at least once. Boards also report connectors without a fan.
    turned: HashSet<String>,
}

impl Sampler {
    pub fn new(paths: Paths) -> Self {
        Sampler { paths, names: Names::new(), nvml: Nvml::load(), gauges: Gauges::default(), turned: HashSet::new() }
    }

    pub fn take(&mut self) -> Sample {
        let at = Instant::now();
        let mut groups = cgroup::tree(&self.paths);
        let mem = MemInfo::read(&self.paths);
        cgroup::read_memory(&self.paths, &mut groups);
        let threads = cpu::read(&self.paths);
        cgroup::read_cpu(&self.paths, &mut groups);
        let energy = cpu::energy(&self.paths);
        let disks = disk::read(&self.paths, &mut self.gauges);
        cgroup::read_io(&self.paths, &mut groups);
        let gpus = self.nvml.as_ref().map(Nvml::read).unwrap_or_default();
        let (temperatures, mut fans) = sensors::read(&self.paths, &mut self.gauges);
        self.turned.extend(fans.iter().filter(|f| f.rpm > 0).map(|f| f.id.clone()));
        fans.retain(|f| self.turned.contains(&f.id));
        self.names.keep(&groups);
        // Groups can outlive their programs. What is still charged to them belongs to closed apps.
        let mut alive: Vec<bool> = groups.iter().map(|g| !g.pids.is_empty()).collect();
        for i in (0..groups.len()).rev() {
            if let Some(parent) = groups[i].parent {
                alive[parent] |= alive[i];
            }
        }
        let apps = groups
            .iter()
            .zip(alive)
            .map(|(group, alive)| {
                let only_holds = group.pids.is_empty() && group.path.ends_with(".slice");
                if !alive || only_holds || group.path.is_empty() {
                    return None;
                }
                let unit = apps::unit(&group.path);
                let (key, name) = self.names.name(&self.paths, group, &unit);
                Some(AppName { key, name, kind: unit.kind })
            })
            .collect();
        Sample { at, took: at.elapsed(), mem, groups, apps, threads, energy, disks, temperatures, fans, gpus }
    }
}
