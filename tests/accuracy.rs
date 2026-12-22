//! Creates a known load in a group of its own and checks that exactop shows exactly that.
//! Needs a running systemd user session.
use exactop::Paths;
use exactop::frame::{App, Frame};
use exactop::sample::{Sample, Sampler};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::OnceLock;
use std::thread::sleep;
use std::time::Duration;

const MIB: f64 = (1 << 20) as f64;

/// Builds the load program once. Cargo only does that by itself when all tests are run.
fn program() -> &'static PathBuf {
    static PROGRAM: OnceLock<PathBuf> = OnceLock::new();
    PROGRAM.get_or_init(|| {
        let target = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).parent().unwrap().to_path_buf();
        let built = Command::new(env!("CARGO"))
            .args(["build", "--quiet", "--release", "--example", "load", "--target-dir"])
            .arg(&target)
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .status();
        assert!(built.unwrap().success());
        target.join("release/examples/load")
    })
}

struct Load {
    child: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
    key: String,
    file: Option<PathBuf>,
}

impl Load {
    fn start(kind: &str, size: u32, file: bool) -> Option<Load> {
        Load::limited(kind, kind, size, file, &[])
    }

    fn limited(name: &str, kind: &str, size: u32, file: bool, limits: &[&str]) -> Option<Load> {
        let program = program();
        let id = std::process::id();
        let file = file.then(|| PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-{id}.bin")));
        let mut child = Command::new("systemd-run")
            .args(["--user", "--scope", "--quiet", "--slice=app.slice"])
            .arg(format!("--unit=app-exactoptest{name}-{id}.scope"))
            .args(limits)
            .arg(program)
            .args([kind.to_string(), size.to_string()])
            .args(&file)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("systemd-run is needed for these tests");
        let input = child.stdin.take();
        let output = BufReader::new(child.stdout.take().unwrap());
        let mut load = Load { child, input, output, key: format!("exactoptest{name}"), file };
        (load.answer() == "ready").then_some(load)
    }

    fn answer(&mut self) -> String {
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        line.trim().to_string()
    }

    fn begin(&mut self) {
        writeln!(self.input.as_mut().unwrap(), "go").unwrap();
    }

    fn step(&mut self) {
        self.begin();
        assert_eq!(self.answer(), "done");
    }

    /// Time between the two readings of this load's disk counters. A rate only covers
    /// that time, which is not exactly the time between the starts of two samples.
    fn disk_seconds(&self, before: &Sample, now: &Sample) -> f64 {
        let at = |s: &Sample| {
            let i = s.apps.iter().position(|a| a.as_ref().is_some_and(|a| a.key == self.key)).unwrap();
            s.groups[i].io.as_ref().unwrap().at
        };
        (at(now) - at(before)).as_secs_f64()
    }

    fn app<'a>(&self, frame: &'a Frame) -> &'a App {
        frame.apps.iter().find(|a| a.key == self.key).expect("the load must be listed as an app")
    }
}

impl Drop for Load {
    fn drop(&mut self) {
        drop(self.input.take());
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(file) = &self.file {
            let _ = std::fs::remove_file(file);
        }
    }
}

fn close(name: &str, shown: f64, real: f64, tolerance: f64) {
    println!("{name}: shown {shown:.2}, real {real:.2}, difference {:+.2}%", 100.0 * (shown - real) / real);
    assert!((shown - real).abs() <= real * tolerance, "{name}: shown {shown:.2}, real {real:.2}");
}

fn frame(sampler: &mut Sampler, before: &Sample) -> Frame {
    Frame::between(before, &sampler.take())
}

/// CPU time of a process in seconds, from a counter exactop does not use.
fn cpu_seconds(pid: i32) -> f64 {
    std::fs::read_dir(format!("/proc/{pid}/task"))
        .unwrap()
        .filter_map(|t| std::fs::read_to_string(t.ok()?.path().join("schedstat")).ok()?.split(' ').next()?.parse::<f64>().ok())
        .sum::<f64>()
        / 1e9
}

#[test]
fn own_memory_is_used_not_cached() {
    let mut load = Load::start("ram", 500, false).unwrap();
    let mut sampler = Sampler::new(Paths::default());
    let first = sampler.take();
    let before = frame(&mut sampler, &first);
    load.step();
    let after = frame(&mut sampler, &first);
    let (a, b) = (load.app(&before), load.app(&after));
    close("own memory in MiB", (b.used - a.used) as f64 / MIB, 500.0, 0.01);
    assert!(b.cached.abs_diff(a.cached) < MIB as u64);
}

#[test]
fn files_are_cached_not_used_and_disk_reads_are_exact() {
    let mut load = Load::start("read", 300, true).unwrap();
    let mut sampler = Sampler::new(Paths::default());
    let first = sampler.take();
    let before = frame(&mut sampler, &first);
    load.step();
    let now = sampler.take();
    let after = Frame::between(&first, &now);
    let (a, b) = (load.app(&before), load.app(&after));
    close("cached file in MiB", (b.cached - a.cached) as f64 / MIB, 300.0, 0.02);
    assert!(b.used.saturating_sub(a.used) < 8 * MIB as u64, "reading a file must not look like own memory");
    let traffic = b.traffic().expect("user apps have disk counters");
    close("read from disk in MiB", traffic.read * load.disk_seconds(&first, &now) / MIB, 300.0, 0.03);
}

#[test]
fn disk_writes_are_exact_and_name_the_right_app() {
    let mut load = Load::start("write", 200, true).unwrap();
    let mut sampler = Sampler::new(Paths::default());
    let before = sampler.take();
    load.step();
    let now = sampler.take();
    let after = Frame::between(&before, &now);
    let app = load.app(&after);
    close("written to disk in MiB", app.traffic().unwrap().write * load.disk_seconds(&before, &now) / MIB, 200.0, 0.03);
    for disk in &after.disks {
        let rate = disk.rate.unwrap();
        let sum: f64 = disk.causes.iter().map(|(_, r)| r.sum()).sum();
        assert!(
            (rate.sum() - sum).abs() <= 1.0 + rate.sum() * 0.001,
            "{} shows {} but its causes add up to {sum}",
            disk.name,
            rate.sum()
        );
    }
}

#[test]
fn swapping_to_compressed_ram_is_not_a_disk_write() {
    let zram = std::fs::read_to_string("/proc/swaps").unwrap().lines().skip(1).all(|l| l.starts_with("/dev/zram"));
    if !zram {
        println!("swap is on a disk, skipped");
        return;
    }
    // Only 100 MiB of the 300 MiB may stay in RAM.
    let mut load = Load::limited("swap", "ram", 300, false, &["--property=MemoryHigh=100M"]).unwrap();
    let mut sampler = Sampler::new(Paths::default());
    let before = sampler.take();
    load.step();
    let now = sampler.take();
    let group = now.apps.iter().position(|a| a.as_ref().is_some_and(|a| a.key == load.key)).unwrap();
    let counted: u64 = now.groups[group].io.as_ref().unwrap().value.iter().map(|(_, b)| b.write).sum();
    let after = Frame::between(&before, &now);
    let app = load.app(&after);
    let shown = app.traffic().unwrap().write * load.disk_seconds(&before, &now) / MIB;
    println!(
        "swapped {:.0} MiB, kernel counts {:.0} MiB as written, shown {shown:.1} MiB",
        app.swap.unwrap() as f64 / MIB,
        counted as f64 / MIB
    );
    assert!(app.swap.unwrap() as f64 > 100.0 * MIB, "the load did not swap");
    assert!(shown < 1.0);
}

#[test]
fn cpu_time_is_exact() {
    let load = Load::start("burn", 2, false).unwrap();
    let mut sampler = Sampler::new(Paths::default());
    let before = sampler.take();
    let pid = load.app(&Frame::between(&before, &before)).pids[0];
    let (real, start) = (cpu_seconds(pid), std::time::Instant::now());
    sleep(Duration::from_secs(4));
    let after = frame(&mut sampler, &before);
    let real = (cpu_seconds(pid) - real) / start.elapsed().as_secs_f64();
    close("busy threads", load.app(&after).cpu, real, 0.02);
}

#[test]
fn programs_that_live_for_milliseconds_are_counted() {
    let mut load = Load::start("short", 4, false).unwrap();
    let mut sampler = Sampler::new(Paths::default());
    let before = sampler.take();
    load.step();
    let after = frame(&mut sampler, &before);
    let app = load.app(&after);
    // Fields 14 to 17: own time and the time of all children that ended.
    let stat = std::fs::read_to_string(format!("/proc/{}/stat", app.pids[0])).unwrap();
    let ticks: f64 =
        stat.rsplit(')').next().unwrap().split_whitespace().skip(11).take(4).map(|t| t.parse::<f64>().unwrap()).sum();
    close("seconds of short programs", app.cpu * after.seconds, ticks / 100.0, 0.05);
}

#[test]
fn video_memory_is_exact() {
    let Some(mut load) = Load::start("vram", 256, false) else {
        println!("no CUDA, skipped");
        return;
    };
    let mut sampler = Sampler::new(Paths::default());
    let first = sampler.take();
    let before = frame(&mut sampler, &first);
    load.step();
    let after = frame(&mut sampler, &first);
    close("video memory in MiB", (load.app(&after).vram - load.app(&before).vram) as f64 / MIB, 256.0, 0.01);
}

#[test]
fn totals_are_always_completely_split() {
    let mut sampler = Sampler::new(Paths::default());
    let mut before = sampler.take();
    for _ in 0..5 {
        sleep(Duration::from_millis(700));
        let now = sampler.take();
        let f = Frame::between(&before, &now);
        let m = f.mem.unwrap();
        assert_eq!(m.used + m.cached + m.free, m.total);
        assert_eq!(m.apps + m.zram + m.zswap + m.huge + m.kernel + m.graphics + m.unassigned, m.used);
        let apps = f.apps.iter().map(|a| a.used).sum::<u64>() + f.closed_used;
        assert!(apps.abs_diff(m.apps) < 64 * MIB as u64, "apps {apps}, total {}", m.apps);
        let cpu: f64 = f.apps.iter().map(|a| a.cpu).sum::<f64>() + f.cpu.by_kernel + f.cpu.by_closed;
        println!(
            "CPU {:.3} threads, split {cpu:.3}, second counter off by {:.2}%, RAM assigned {:.1}%, kernel {:.0} MiB",
            f.cpu.busy,
            f.check.cpu_gap,
            f.check.ram_assigned,
            m.kernel as f64 / MIB
        );
        assert!((cpu - f.cpu.busy).abs() < 0.03 * f.cpu.threads() as f64, "CPU {} but split {cpu}", f.cpu.busy);
        before = now;
    }
}
