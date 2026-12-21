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

pub const INTERVAL: Duration = Duration::from_secs(1);

/// Which single processes are on the screen. Reading them all takes a while, so it only
/// happens when they are looked at.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Wanted {
    #[default]
    Nothing,
    App(String),
    All,
}

#[derive(Clone, Debug)]
pub struct ProcessUse {
    pub pid: i32,
    pub command: String,
    pub app: String,
    pub app_name: String,
    pub used: u64,
    pub cached: u64,
    pub swap: u64,
    /// `None` until it was seen twice. 1.0 is one thread fully busy.
    pub cpu: Option<f64>,
    pub io: Option<Rate>,
}

pub type Places = BTreeMap<String, Vec<String>>;

pub enum Update {
    Frame(Box<Frame>, Places),
    Processes(Wanted, Vec<ProcessUse>),
}

/// Processor time and disk traffic of a process so far.
type Counters = (Timed<u64>, Option<Timed<Bytes>>);

#[derive(Default)]
struct Tracker {
    /// By pid and start time, because pids are used again.
    last: HashMap<(i32, u64), Counters>,
}

impl Tracker {
    fn read(&mut self, paths: &Paths, frame: &Frame, wanted: &Wanted) -> Vec<ProcessUse> {
        let mut seen = HashMap::new();
        let mut list = Vec::new();
        for app in &frame.apps {
            if !(*wanted == Wanted::All || matches!(wanted, Wanted::App(key) if *key == app.key)) {
                continue;
            }
            for p in app.pids.iter().filter_map(|pid| process::read(paths, *pid)) {
                let ticks = Timed { at: p.stat.at, value: p.stat.value.ticks };
                let id = (p.pid, p.stat.value.start);
                let old = self.last.get(&id);
                let seconds = |now: Instant, then: Instant| (now - then).as_secs_f64().max(1e-3);
                // The kernel counts in steps of 10 ms.
                let cpu = old.map(|(t, _)| ticks.value.saturating_sub(t.value) as f64 / 100.0 / seconds(ticks.at, t.at));
                let io = old.and_then(|(_, io)| Some((p.io?, (*io)?))).map(|(now, then)| {
                    let rate = |a: u64, b: u64| a.saturating_sub(b) as f64 / seconds(now.at, then.at);
                    Rate { read: rate(now.value.read, then.value.read), write: rate(now.value.write, then.value.write) }
                });
                seen.insert(id, (ticks, p.io));
                list.push(ProcessUse {
                    pid: p.pid,
                    command: p.command,
                    app: app.key.clone(),
                    app_name: app.name.clone(),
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
    wishes: Sender<Wanted>,
    /// Gets a byte with every update, so that waiting for keys also ends then.
    wake: UnixStream,
}

impl Collector {
    pub fn start(paths: Paths) -> std::io::Result<Collector> {
        let (send, updates) = channel();
        let (wishes, wanted) = channel();
        let (wake, mut waker) = UnixStream::pair()?;
        wake.set_nonblocking(true)?;
        waker.set_nonblocking(true)?;
        thread::spawn(move || {
            run(paths, &wanted, &mut |update| {
                let sent = send.send(update).is_ok();
                let _ = waker.write(&[1]);
                sent
            })
        });
        Ok(Collector { updates, wishes, wake })
    }

    pub fn want(&self, wanted: Wanted) {
        let _ = self.wishes.send(wanted);
    }

    pub fn fd(&self) -> RawFd {
        self.wake.as_raw_fd()
    }

    pub fn updates(&self) -> impl Iterator<Item = Update> {
        let _ = (&self.wake).read(&mut [0; 64]);
        self.updates.try_iter()
    }
}

fn run(paths: Paths, wishes: &Receiver<Wanted>, send: &mut dyn FnMut(Update) -> bool) {
    let mut sampler = Sampler::new(paths);
    let mut tracker = Tracker::default();
    let mut wanted = Wanted::Nothing;
    let mut places = (Instant::now(), disk::mounts(&sampler.paths));
    let mut before = sampler.take();
    let mut frame = Frame::default();
    // The first picture should not take a whole second.
    let mut next = Instant::now() + INTERVAL / 4;
    loop {
        match wishes.recv_timeout(next.saturating_duration_since(Instant::now())) {
            Ok(wish) => {
                if wish != wanted {
                    wanted = wish;
                    tracker = Tracker::default();
                }
                let list = tracker.read(&sampler.paths, &frame, &wanted);
                if wanted != Wanted::Nothing && !send(Update::Processes(wanted.clone(), list)) {
                    return;
                }
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => {}
        }
        // After a pause, such as a suspended computer, do not try to catch up.
        next = (next + INTERVAL).max(Instant::now() + INTERVAL / 2);
        if places.0.elapsed() > Duration::from_secs(10) {
            places = (Instant::now(), disk::mounts(&sampler.paths));
        }
        let now = sampler.take();
        frame = Frame::between(&before, &now);
        before = now;
        if !send(Update::Frame(Box::new(frame.clone()), places.1.clone())) {
            return;
        }
        if wanted != Wanted::Nothing {
            let list = tracker.read(&sampler.paths, &frame, &wanted);
            if !send(Update::Processes(wanted.clone(), list)) {
                return;
            }
        }
    }
}
