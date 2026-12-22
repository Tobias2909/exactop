//! What is shown: two samples turned into numbers that add up.
use crate::Timed;
use crate::apps::Kind;
use crate::cgroup::{Group, GroupMem};
use crate::disk::Work;
use crate::gpu::Gpu;
use crate::mem::{self, Memory};
use crate::parse::{Bytes, Dev};
use crate::sample::{AppName, Sample};
use crate::sensors::{Fan, Temperature};
use std::collections::{BTreeMap, HashMap};
use std::time::Instant;

/// Bytes per second.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rate {
    pub read: f64,
    pub write: f64,
}

impl Rate {
    pub fn sum(self) -> f64 {
        self.read + self.write
    }
    pub fn plus(self, o: Rate) -> Rate {
        Rate { read: self.read + o.read, write: self.write + o.write }
    }
    fn minus(self, o: Rate) -> Rate {
        Rate { read: (self.read - o.read).max(0.0), write: (self.write - o.write).max(0.0) }
    }
}

#[derive(Clone, Debug)]
pub struct App {
    pub key: String,
    pub name: String,
    pub kind: Kind,
    pub used: u64,
    pub cached: u64,
    pub swap: Option<u64>,
    /// RAM zswap takes for its swapped memory. It is not part of `used`.
    pub zswap: u64,
    /// 1.0 is one thread fully busy.
    pub cpu: f64,
    /// Per disk. `None` if the kernel does not count this app on its own.
    pub io: Option<BTreeMap<Dev, Rate>>,
    pub vram: u64,
    /// Estimated share of the graphics card in percent.
    pub gpu: f64,
    /// The driver does not tell about all of its programs, so `vram` and `gpu` can be too low.
    pub gpu_partly: bool,
    pub pids: Vec<i32>,
}

impl App {
    pub fn traffic(&self) -> Option<Rate> {
        self.io.as_ref().map(|io| io.values().fold(Rate::default(), |a, b| a.plus(*b)))
    }

    fn add_traffic(&mut self, more: &BTreeMap<Dev, Rate>) {
        let sum = self.io.get_or_insert_default();
        for (dev, rate) in more {
            let total = sum.entry(*dev).or_default();
            *total = total.plus(*rate);
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Cause {
    /// Index into `Frame::apps`.
    App(usize),
    /// Several services the kernel only counts together.
    Together(String),
    Closed,
    /// The kernel itself, such as file system housekeeping.
    Unassigned,
}

/// What can keep a disk busy while hardly any data moves.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum SmallWork {
    /// Telling an SSD which blocks are free.
    Trim,
    /// Programs that want little data to be stored at once, which makes the disk confirm it.
    Saves,
    #[default]
    Requests,
}

#[derive(Clone, Debug)]
pub struct DiskUse {
    pub name: String,
    pub model: Option<String>,
    pub size: u64,
    pub spins: bool,
    pub celsius: Option<f32>,
    pub rate: Option<Rate>,
    /// Share of the time with at least one request running, in percent.
    pub busy: Option<f64>,
    pub small_work: SmallWork,
    /// Who caused the traffic, biggest first. Adds up to `rate`.
    pub causes: Vec<(Cause, Rate)>,
}

#[derive(Clone, Debug)]
pub struct NetUse {
    pub id: String,
    pub name: String,
    pub mbit: Option<u32>,
    /// `read` is what comes in. `None` until it was seen twice.
    pub rate: Option<Rate>,
}

#[derive(Clone, Debug, Default)]
pub struct Core {
    pub threads: Vec<f64>,
    pub mhz: Option<u32>,
}

#[derive(Clone, Debug, Default)]
pub struct Cpu {
    /// 1.0 is one thread fully busy, so the maximum is the number of threads.
    pub busy: f64,
    pub by_kernel: f64,
    pub by_closed: f64,
    pub cores: Vec<Core>,
    pub watts: Option<f64>,
}

impl Cpu {
    pub fn threads(&self) -> usize {
        self.cores.iter().map(|c| c.threads.len()).sum()
    }
}

/// How well the numbers fit together. Shown to the user and used by the tests.
#[derive(Clone, Copy, Debug, Default)]
pub struct Check {
    /// Share of the used RAM and cache that has an owner, in percent.
    pub ram_assigned: f64,
    /// Difference between the two independent CPU totals, in percent of all threads.
    pub cpu_gap: f64,
}

#[derive(Clone, Debug, Default)]
pub struct Frame {
    pub seconds: f64,
    pub mem: Option<Memory>,
    /// RAM still charged for apps that are already closed.
    pub closed_used: u64,
    pub closed_swap: u64,
    pub closed_zswap: u64,
    pub cpu: Cpu,
    pub apps: Vec<App>,
    pub disks: Vec<DiskUse>,
    pub net: Vec<NetUse>,
    pub gpus: Vec<Gpu>,
    pub temperatures: Vec<Temperature>,
    pub fans: Vec<Fan>,
    pub check: Check,
}

/// `before` is `None` for something that did not exist yet, which started at zero.
/// The place of an app in the list, which gets it if it is new.
fn place<'a>(apps: &mut Vec<App>, index: &mut HashMap<&'a str, usize>, name: &'a AppName) -> usize {
    *index.entry(&name.key).or_insert_with(|| {
        apps.push(App {
            key: name.key.clone(),
            name: name.name.clone(),
            kind: name.kind,
            used: 0,
            cached: 0,
            swap: None,
            zswap: 0,
            cpu: 0.0,
            io: None,
            vram: 0,
            gpu: 0.0,
            gpu_partly: false,
            pids: Vec::new(),
        });
        apps.len() - 1
    })
}

fn slice_name(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.strip_suffix(".slice").map_or(name, |n| n.strip_prefix("app-").unwrap_or(n))
}

/// Some services get a slice of their own, and the kernel counts disk traffic only for that.
/// With a single app in it, now and before, the traffic is known to be from this app. The
/// two slices full of services do not count, there others come and go all the time.
fn only_app<'a>(before: &Sample, now: &'a Sample, group: usize) -> Option<&'a AppName> {
    fn all(sample: &Sample, group: usize) -> Vec<&AppName> {
        let below = sample.groups[group].children.iter();
        below.flat_map(|c| sample.apps[*c].iter().chain(all(sample, *c))).collect()
    }
    let Group { path, id, .. } = &now.groups[group];
    if path == "/system.slice" || path.ends_with("/session.slice") {
        return None;
    }
    let names = all(now, group);
    let old = before.groups.iter().position(|g| g.id == *id).map_or(Vec::new(), |i| all(before, i));
    let first = *names.first()?;
    names.iter().chain(&old).all(|n| n.key == first.key).then_some(first)
}

fn per_second(now: Timed<u64>, before: Option<Timed<u64>>, last_look: Instant) -> f64 {
    let (value, at) = before.map_or((0, last_look), |b| (b.value, b.at));
    let seconds = now.at.saturating_duration_since(at).as_secs_f64();
    if seconds > 0.0 { now.value.saturating_sub(value) as f64 / seconds } else { 0.0 }
}

fn rates(now: &Timed<Vec<(Dev, Bytes)>>, before: Option<&Timed<Vec<(Dev, Bytes)>>>, last_look: Instant) -> BTreeMap<Dev, Rate> {
    let old = |dev: &Dev| before.map(|b| (b.at, b.value.iter().find(|(d, _)| d == dev).map_or(Bytes::default(), |(_, b)| *b)));
    let one = |new: u64, old: Option<(Instant, u64)>| {
        per_second(Timed { at: now.at, value: new }, old.map(|(at, value)| Timed { at, value }), last_look)
    };
    now.value
        .iter()
        .map(|(dev, bytes)| {
            let old = old(dev);
            let read = one(bytes.read, old.map(|(at, b)| (at, b.read)));
            let write = one(bytes.write, old.map(|(at, b)| (at, b.write)));
            (*dev, Rate { read, write })
        })
        .collect()
}

impl Frame {
    pub fn between(before: &Sample, now: &Sample) -> Frame {
        let known: HashMap<u64, usize> = before.groups.iter().enumerate().map(|(i, g)| (g.id, i)).collect();
        let old = |i: usize| known.get(&now.groups[i].id).map(|o| &before.groups[*o]).filter(|o| o.path == now.groups[i].path);

        let cpu: Vec<Option<f64>> = (0..now.groups.len())
            .map(|i| Some(per_second(now.groups[i].cpu?, old(i).and_then(|o| o.cpu), before.at) / 1e6))
            .collect();
        // Swap in compressed RAM also has counters here, but nothing of it reaches a disk.
        let is_disk = |dev: &Dev| now.disks.iter().any(|d| d.dev == *dev);
        let io: Vec<Option<BTreeMap<Dev, Rate>>> = (0..now.groups.len())
            .map(|i| {
                let mut all = rates(now.groups[i].io.as_ref()?, old(i).and_then(|o| o.io.as_ref()), before.at);
                all.retain(|dev, _| is_disk(dev));
                Some(all)
            })
            .collect();

        let mut frame = Frame { seconds: (now.at - before.at).as_secs_f64(), ..Frame::default() };
        let mut index: HashMap<&str, usize> = HashMap::new();
        let mut causes: Vec<(Cause, Dev, Rate)> = Vec::new();
        let mut closed_cached = 0;

        for (i, group) in now.groups.iter().enumerate() {
            // Counters contain everything below them. What is left after taking the groups
            // below away belongs to this group, or to apps in it that have ended.
            let below = |f: &dyn Fn(usize) -> f64| group.children.iter().map(|c| f(*c)).sum::<f64>();
            let own_cpu = (cpu[i].unwrap_or(0.0) - below(&|c| cpu[c].unwrap_or(0.0))).max(0.0);
            let own = |f: &dyn Fn(&GroupMem) -> u64| {
                let sum = |g: &Group| g.mem.as_ref().map_or(0, f);
                sum(group).saturating_sub(group.children.iter().map(|c| sum(&now.groups[*c])).sum())
            };
            let cached = own(&|m| m.cached);
            let used = own(&|m| m.current).saturating_sub(cached);
            let swap = own(&|m| m.swap.unwrap_or(0));
            let zswap = own(&|m| m.zswap);
            let own_io = io[i].as_ref().map(|all| {
                let mut left = all.clone();
                for child in &group.children {
                    for (dev, rate) in io[*child].iter().flatten() {
                        if let Some(l) = left.get_mut(dev) {
                            *l = l.minus(*rate);
                        }
                    }
                }
                left.retain(|_, r| r.sum() > 0.0);
                left
            });

            let Some(name) = &now.apps[i] else {
                if group.path.is_empty() {
                    continue;
                }
                frame.closed_used += used;
                frame.closed_swap += swap;
                frame.closed_zswap += zswap;
                closed_cached += cached;
                frame.cpu.by_closed += own_cpu;
                let split = group.children.iter().all(|c| io[*c].is_some());
                if let (false, Some(own_io), Some(name)) = (split, &own_io, only_app(before, now, i)) {
                    let at = place(&mut frame.apps, &mut index, name);
                    frame.apps[at].add_traffic(own_io);
                    causes.extend(own_io.iter().map(|(dev, rate)| (Cause::App(at), *dev, *rate)));
                    continue;
                }
                let cause = match (split, group.path.as_str()) {
                    (true, _) => Cause::Closed,
                    (false, "/system.slice") => Cause::Together("system services".into()),
                    (false, path) if path.ends_with("/session.slice") => Cause::Together("desktop session".into()),
                    (false, path) => Cause::Together(slice_name(path).into()),
                };
                causes.extend(own_io.into_iter().flatten().map(|(dev, rate)| (cause.clone(), dev, rate)));
                continue;
            };
            let at = place(&mut frame.apps, &mut index, name);
            let app = &mut frame.apps[at];
            app.used += used;
            app.cached += cached;
            app.zswap += zswap;
            if group.mem.as_ref().is_some_and(|m| m.swap.is_some()) {
                app.swap = Some(app.swap.unwrap_or(0) + swap);
            }
            app.cpu += own_cpu;
            app.pids.extend(&group.pids);
            if let Some(own_io) = own_io {
                app.add_traffic(&own_io);
                causes.extend(own_io.into_iter().map(|(dev, rate)| (Cause::App(at), dev, rate)));
            }
        }
        frame.read_gpus(now);
        frame.read_cpu(before, now, &cpu);
        frame.read_disks(before, now, causes);
        frame.read_net(before, now);
        if let Some(info) = &now.mem {
            let used = frame.apps.iter().map(|a| a.used).sum::<u64>() + frame.closed_used;
            let cached = frame.apps.iter().map(|a| a.cached).sum::<u64>() + closed_cached;
            let memory = mem::balance(info, used, cached, now.driver);
            let filled = memory.total.saturating_sub(memory.free).max(1);
            frame.check.ram_assigned = 100.0 * (1.0 - memory.unassigned as f64 / filled as f64);
            frame.mem = Some(memory);
        }
        frame.temperatures = now.temperatures.clone();
        frame.fans = now.fans.clone();
        frame
    }

    fn read_gpus(&mut self, now: &Sample) {
        let owner: HashMap<i32, usize> =
            self.apps.iter().enumerate().flat_map(|(i, a)| a.pids.iter().map(move |p| (*p, i))).collect();
        // Loads and memory of several cards cannot be added up, so the apps have those of the first.
        if let Some(gpu) = now.gpus.first() {
            for (pid, bytes) in &gpu.vram_by_pid {
                if let Some(i) = owner.get(pid) {
                    self.apps[*i].vram += bytes;
                }
            }
            for pid in gpu.percent_by_pid.keys() {
                if let Some(i) = owner.get(pid) {
                    self.apps[*i].gpu += gpu.percent_of(*pid);
                }
            }
            for i in gpu.hidden.iter().filter_map(|pid| owner.get(pid)) {
                self.apps[*i].gpu_partly = true;
            }
        }
        self.gpus = now.gpus.clone();
    }

    fn read_cpu(&mut self, before: &Sample, now: &Sample, cpu: &[Option<f64>]) {
        let mut cores: BTreeMap<u32, Core> = BTreeMap::new();
        let mut second_total = 0.0;
        for thread in &now.threads {
            let Some(old) = before.threads.iter().find(|t| t.cpu == thread.cpu) else { continue };
            let total = thread.ticks.total.saturating_sub(old.ticks.total);
            let busy = thread.ticks.busy.saturating_sub(old.ticks.busy);
            let load = if total > 0 { (busy as f64 / total as f64).min(1.0) } else { 0.0 };
            second_total += load;
            let core = cores.entry(thread.core).or_default();
            core.threads.push(load);
            core.mhz = core.mhz.max(thread.mhz);
        }
        let top: f64 = now.groups.first().map_or(0.0, |root| root.children.iter().filter_map(|c| cpu[*c]).sum());
        // The total comes from the same counters as the apps, so that the sums fit.
        self.cpu.busy = cpu.first().copied().flatten().unwrap_or(second_total).max(top);
        self.cpu.by_kernel = self.cpu.busy - top;
        self.cpu.cores = cores.into_values().collect();
        let threads = self.cpu.threads().max(1) as f64;
        self.check.cpu_gap = 100.0 * (self.cpu.busy - second_total).abs() / threads;
        if let (Some(old), Some(new)) = (before.energy, now.energy) {
            let used = match new.value.used.checked_sub(old.value.used) {
                Some(used) => used,
                None => (new.value.used + new.value.wraps_at).saturating_sub(old.value.used),
            };
            let seconds = (new.at - old.at).as_secs_f64();
            self.cpu.watts = (seconds > 0.0).then(|| used as f64 / 1e6 / seconds);
        }
    }

    fn read_net(&mut self, before: &Sample, now: &Sample) {
        for new in &now.net {
            let old = before.net.iter().find(|o| o.id == new.id).and_then(|o| o.bytes);
            let rate = new.bytes.zip(old).map(|(new, old)| {
                let one = |f: fn(&Bytes) -> u64| {
                    per_second(
                        Timed { at: new.at, value: f(&new.value) },
                        Some(Timed { at: old.at, value: f(&old.value) }),
                        before.at,
                    )
                };
                Rate { read: one(|b| b.read), write: one(|b| b.write) }
            });
            self.net.push(NetUse { id: new.id.clone(), name: new.name.clone(), mbit: new.mbit, rate });
        }
    }

    fn read_disks(&mut self, before: &Sample, now: &Sample, causes: Vec<(Cause, Dev, Rate)>) {
        for disk in &now.disks {
            let mut mine: Vec<(Cause, Rate)> = Vec::new();
            for (cause, _, rate) in causes.iter().filter(|(_, dev, _)| *dev == disk.dev) {
                match mine.iter_mut().find(|(c, _)| c == cause) {
                    Some((_, sum)) => *sum = sum.plus(*rate),
                    None => mine.push((cause.clone(), *rate)),
                }
            }
            let sum = mine.iter().fold(Rate::default(), |a, (_, r)| a.plus(*r));
            let old = before.disks.iter().find(|d| d.name == disk.name && d.dev == disk.dev);
            let mut use_ = DiskUse {
                name: disk.name.clone(),
                model: disk.model.clone(),
                size: disk.size,
                spins: disk.spins,
                celsius: disk.celsius,
                rate: None,
                busy: None,
                small_work: SmallWork::default(),
                causes: Vec::new(),
            };
            if let (Some(new), Some(old)) = (disk.work, old.and_then(|d| d.work)) {
                let rate = |f: fn(&Work) -> u64| {
                    per_second(
                        Timed { at: new.at, value: f(&new.value) },
                        Some(Timed { at: old.at, value: f(&old.value) }),
                        before.at,
                    )
                };
                let own = Rate { read: rate(|v| v.bytes.read), write: rate(|v| v.bytes.write) };
                let rest = own.minus(sum);
                if rest.sum() > 0.0 {
                    mine.push((Cause::Unassigned, rest));
                }
                use_.rate = Some(Rate { read: own.read.max(sum.read), write: own.write.max(sum.write) });
                use_.busy = Some((rate(|v| v.busy) / 10.0).min(100.0));
                let (trim, flush) = (rate(|v| v.trim), rate(|v| v.flush));
                use_.small_work = match () {
                    _ if trim > flush => SmallWork::Trim,
                    _ if flush > 0.0 => SmallWork::Saves,
                    _ => SmallWork::Requests,
                };
            }
            mine.sort_by(|a, b| b.1.sum().total_cmp(&a.1.sum()));
            use_.causes = mine;
            self.disks.push(use_);
        }
    }
}
