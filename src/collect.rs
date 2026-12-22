//! Reads everything in a thread of its own, so that the keys always react at once.
use crate::frame::{Frame, Rate};
use crate::parse::Bytes;
use crate::process;
use crate::sample::Sampler;
use crate::{Paths, Timed, disk};
use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::net::UnixStream;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct ProcessUse {
    pub pid: i32,
    /// In clock ticks since the computer started.
    pub start: u64,
    pub program: String,
    pub arguments: String,
    /// The key of its app.
    pub app: String,
    pub used: u64,
    pub cached: u64,
    pub swap: u64,
    /// `None` until it was seen twice. 1.0 is one thread fully busy.
    pub cpu: Option<f64>,
    pub io: Option<Rate>,
}

pub type Places = BTreeMap<String, Vec<String>>;

/// Everything of one moment.
pub struct Update {
    pub frame: Frame,
    pub places: Places,
    pub processes: Vec<ProcessUse>,
    /// The time between two readings that was set.
    pub every: Duration,
}

/// What was read of a process the last time.
struct Known {
    ticks: Timed<u64>,
    io: Option<Timed<Bytes>>,
    name: String,
    command: Timed<(String, String)>,
}

/// Command lines hardly ever change, except when a process turns into another program, and
/// then its name changes too.
const COMMAND_AGE: Duration = Duration::from_secs(5);

#[derive(Default)]
struct Tracker {
    /// By pid and start time, because pids are used again.
    last: HashMap<(i32, u64), Known>,
}

impl Tracker {
    fn read(&mut self, paths: &Paths, frame: &Frame) -> Vec<ProcessUse> {
        let mut seen = HashMap::new();
        let mut list = Vec::new();
        for app in &frame.apps {
            for pid in &app.pids {
                let mut asked = Instant::now();
                let p = process::read(paths, *pid, |stat| {
                    let old = self.last.get(&(*pid, stat.start))?;
                    let fresh = old.name == stat.name && old.command.at.elapsed() < COMMAND_AGE;
                    fresh.then(|| {
                        asked = old.command.at;
                        old.command.value.clone()
                    })
                });
                let Some(p) = p else { continue };
                let ticks = Timed { at: p.stat.at, value: p.stat.value.ticks };
                let id = (p.pid, p.stat.value.start);
                let old = self.last.get(&id);
                let seconds = |now: Instant, then: Instant| (now - then).as_secs_f64().max(1e-3);
                // The kernel counts in steps of 10 ms.
                let cpu = old.map(|o| ticks.value.saturating_sub(o.ticks.value) as f64 / 100.0 / seconds(ticks.at, o.ticks.at));
                let io = old.and_then(|o| Some((p.io?, o.io?))).map(|(now, then)| {
                    let rate = |a: u64, b: u64| a.saturating_sub(b) as f64 / seconds(now.at, then.at);
                    Rate { read: rate(now.value.read, then.value.read), write: rate(now.value.write, then.value.write) }
                });
                let command = Timed { at: asked, value: (p.program.clone(), p.arguments.clone()) };
                seen.insert(id, Known { ticks, io: p.io, name: p.stat.value.name, command });
                list.push(ProcessUse {
                    pid: p.pid,
                    start: p.stat.value.start,
                    program: p.program,
                    arguments: p.arguments,
                    app: app.key.clone(),
                    used: p.used,
                    cached: p.cached,
                    swap: p.swap,
                    cpu,
                    io,
                });
            }
        }
        self.last = seen;
        list
    }
}

pub struct Collector {
    updates: Receiver<Update>,
    changes: Sender<Duration>,
    /// Gets a byte with every update, so that waiting for keys also ends then.
    wake: UnixStream,
}

impl Collector {
    pub fn start(paths: Paths, every: Duration) -> std::io::Result<Collector> {
        let (send, updates) = channel();
        let (changes, changed) = channel();
        let (wake, mut waker) = UnixStream::pair()?;
        wake.set_nonblocking(true)?;
        waker.set_nonblocking(true)?;
        thread::spawn(move || {
            run(paths, every, &changed, &mut |update| {
                let sent = send.send(update).is_ok();
                let _ = waker.write(&[1]);
                sent
            })
        });
        Ok(Collector { updates, changes, wake })
    }

    /// Counts from the last reading on, so a shorter time is noticed at once.
    pub fn set_refresh(&self, every: Duration) {
        let _ = self.changes.send(every);
    }

    pub fn fd(&self) -> RawFd {
        self.wake.as_raw_fd()
    }

    pub fn updates(&self) -> impl Iterator<Item = Update> {
        let _ = (&self.wake).read(&mut [0; 64]);
        self.updates.try_iter()
    }
}

fn run(paths: Paths, mut every: Duration, changed: &Receiver<Duration>, send: &mut dyn FnMut(Update) -> bool) {
    let mut sampler = Sampler::new(paths);
    let mut tracker = Tracker::default();
    let mut places = (Instant::now(), disk::mounts(&sampler.paths));
    let mut before = sampler.take();
    // Load needs two readings, so take the first one of every process now.
    tracker.read(&sampler.paths, &Frame::between(&before, &before));
    // The first picture should not take long.
    let mut next = Instant::now() + every.min(Duration::from_secs(1)) / 4;
    loop {
        loop {
            match changed.recv_timeout(next.saturating_duration_since(Instant::now())) {
                Ok(new) => (every, next) = (new, before.at + new),
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
        // After a pause, such as a suspended computer, do not try to catch up.
        next = (next + every).max(Instant::now() + every / 2);
        if places.0.elapsed() > Duration::from_secs(10) {
            places = (Instant::now(), disk::mounts(&sampler.paths));
        }
        let now = sampler.take();
        let frame = Frame::between(&before, &now);
        before = now;
        let processes = tracker.read(&sampler.paths, &frame);
        if !send(Update { frame, places: places.1.clone(), processes, every }) {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::Kind;
    use crate::frame::App;
    use std::process::{Child, Command};

    /// The program that `child` is after another reading.
    fn program(tracker: &mut Tracker, frame: &Frame, child: &Child) -> String {
        let list = tracker.read(&Paths::default(), frame);
        list.iter().find(|p| p.pid == child.id() as i32).unwrap().program.clone()
    }

    #[test]
    fn a_process_that_turns_into_another_program_gets_its_name() {
        let mut child =
            Command::new("sh").args(["-c", "read x; exec sleep 20"]).stdin(std::process::Stdio::piped()).spawn().unwrap();
        let app = App {
            key: String::new(),
            name: String::new(),
            kind: Kind::App,
            used: 0,
            cached: 0,
            swap: None,
            zswap: 0,
            cpu: 0.0,
            io: None,
            vram: 0,
            gpu: 0.0,
            gpu_partly: false,
            pids: vec![child.id() as i32],
        };
        let frame = Frame { apps: vec![app], ..Frame::default() };
        let mut tracker = Tracker::default();
        thread::sleep(Duration::from_millis(100));
        let before = program(&mut tracker, &frame, &child);
        child.stdin.take().unwrap().write_all(b"\n").unwrap();
        thread::sleep(Duration::from_millis(100));
        let after = program(&mut tracker, &frame, &child);
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!((before.as_str(), after.as_str()), ("sh", "sleep"));
    }

    #[test]
    fn a_new_refresh_counts_at_once() {
        let collector = Collector::start(Paths::default(), Duration::from_secs(60)).unwrap();
        let next = |most: f64| {
            let start = Instant::now();
            loop {
                if let Some(update) = collector.updates().next() {
                    return update;
                }
                assert!(start.elapsed().as_secs_f64() < most, "nothing new for {most} s");
                thread::sleep(Duration::from_millis(5));
            }
        };
        assert_eq!(next(5.0).every, Duration::from_secs(60));
        let every = Duration::from_millis(500);
        collector.set_refresh(every);
        for _ in 0..3 {
            let update = next(2.0);
            assert_eq!(update.every, every);
            assert!((0.45..0.8).contains(&update.frame.seconds), "{} s", update.frame.seconds);
        }
    }
}
