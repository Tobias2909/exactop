//! Draws one screen with invented programs, for the pictures in the README.
//!
//! `cargo run --release --example demo -- 223x57 Neon f` prints it for a true color terminal.
//! Everything after the theme is pressed like on the keyboard, `click:10,29` is a click.
use exactop::apps::Kind;
use exactop::collect::{ProcessUse, Update};
use exactop::config::Config;
use exactop::frame::{App, Cause, Check, Core, Cpu, DiskUse, Frame, NetUse, Rate};
use exactop::gpu::Gpu;
use exactop::history::History;
use exactop::mem::Memory;
use exactop::sensors::{Fan, Temperature};
use exactop::term::Key;
use exactop::ui::{Ui, View};
use std::collections::BTreeMap;
use std::time::Duration;

const GIB: f64 = (1u64 << 30) as f64;
const MB: f64 = 1e6;
const THREADS: usize = 16;
/// How many seconds the graphs reach back.
const LAST: usize = 402;

/// Name, processes, GiB used, cached and in swap, percent CPU and GPU, GiB VRAM, MB/s read
/// and written, and the disk.
type Line = (&'static str, usize, [f64; 3], [f64; 2], f64, [f64; 2], usize);

const APPS: [Line; 34] = [
    ("Blender", 1, [6.84, 0.92, 0.0], [31.0, 46.0], 5.10, [0.0, 38.0], 1),
    ("Firefox", 23, [3.41, 1.12, 0.35], [2.6, 6.0], 0.62, [0.0, 0.9], 0),
    ("cargo · exactop", 9, [2.18, 1.46, 0.0], [17.0, 0.0], 0.0, [3.2, 21.0], 0),
    ("Steam", 18, [0.72, 0.31, 0.41], [0.9, 0.0], 0.24, [0.0, 64.0], 2),
    ("plasmashell", 4, [0.61, 0.12, 0.22], [0.3, 1.0], 0.41, [0.0, 0.0], 0),
    ("OBS Studio", 3, [0.58, 0.09, 0.0], [4.1, 9.0], 0.55, [0.0, 6.4], 1),
    ("Thunderbird", 5, [0.47, 0.28, 0.19], [0.2, 0.0], 0.09, [0.0, 0.0], 0),
    ("kwin_wayland", 3, [0.31, 0.05, 0.08], [0.8, 5.0], 0.38, [0.0, 0.0], 0),
    ("Kdenlive", 2, [0.29, 0.41, 0.36], [0.0, 0.0], 0.12, [0.0, 0.0], 1),
    ("GIMP", 2, [0.24, 0.17, 0.31], [0.0, 0.0], 0.0, [0.0, 0.0], 1),
    ("LibreOffice", 3, [0.19, 0.22, 0.27], [0.0, 0.0], 0.0, [0.0, 0.0], 0),
    ("Dolphin", 4, [0.13, 0.08, 0.05], [0.1, 0.0], 0.04, [0.0, 0.0], 0),
    ("Konsole", 6, [0.11, 0.05, 0.02], [0.2, 0.0], 0.03, [0.0, 0.0], 0),
    ("Syncthing", 1, [0.09, 0.34, 0.03], [0.4, 0.0], 0.0, [12.0, 0.0], 3),
    ("KeePassXC", 1, [0.08, 0.04, 0.04], [0.0, 0.0], 0.02, [0.0, 0.0], 0),
    ("xdg-desktop-portal-kde", 1, [0.05, 0.01, 0.03], [0.0, 0.0], 0.02, [0.0, 0.0], 0),
    ("pipewire", 1, [0.03, 0.01, 0.0], [0.3, 0.0], 0.0, [0.0, 0.0], 0),
    ("systemd-journald", 1, [0.03, 0.06, 0.01], [0.0, 0.0], 0.0, [-1.0, 0.0], 0),
    ("NetworkManager", 1, [0.02, 0.01, 0.0], [0.0, 0.0], 0.0, [-1.0, 0.0], 0),
    ("dbus-broker", 2, [0.02, 0.0, 0.0], [0.1, 0.0], 0.0, [-1.0, 0.0], 0),
    ("bluetoothd", 1, [0.01, 0.0, 0.0], [0.0, 0.0], 0.0, [-1.0, 0.0], 0),
    ("polkitd", 1, [0.01, 0.0, 0.01], [0.0, 0.0], 0.0, [-1.0, 0.0], 0),
    ("wireplumber", 1, [0.01, 0.01, 0.0], [0.0, 0.0], 0.0, [0.0, 0.0], 0),
    ("kactivitymanagerd", 1, [0.01, 0.01, 0.0], [0.0, 0.0], 0.0, [0.0, 0.0], 0),
    ("cupsd", 1, [0.01, 0.0, 0.0], [0.0, 0.0], 0.0, [-1.0, 0.0], 0),
    ("udisksd", 1, [0.01, 0.0, 0.0], [0.0, 0.0], 0.0, [-1.0, 0.0], 0),
    ("smartd", 1, [0.01, 0.0, 0.0], [0.0, 0.0], 0.0, [-1.0, 0.0], 0),
    ("avahi-daemon", 1, [0.01, 0.0, 0.0], [0.0, 0.0], 0.0, [-1.0, 0.0], 0),
    ("kded6", 1, [0.02, 0.01, 0.01], [0.0, 0.0], 0.0, [0.0, 0.0], 0),
    ("powerdevil", 1, [0.01, 0.0, 0.01], [0.0, 0.0], 0.0, [0.0, 0.0], 0),
    ("gvfsd", 3, [0.01, 0.0, 0.0], [0.0, 0.0], 0.0, [0.0, 0.0], 0),
    ("rtkit-daemon", 1, [0.01, 0.0, 0.0], [0.0, 0.0], 0.0, [-1.0, 0.0], 0),
    ("upowerd", 1, [0.01, 0.0, 0.0], [0.0, 0.0], 0.0, [-1.0, 0.0], 0),
    ("user@1000", 2, [0.01, 0.0, 0.0], [0.0, 0.0], 0.0, [0.0, 0.0], 0),
];

/// The large programs: app, program, how many, and the share of the app each one has.
const PROGRAMS: [(usize, &str, usize, f64); 5] = [
    (1, "Isolated Web Co", 3, 0.16),
    (1, "WebExtensions", 1, 0.12),
    (2, "rustc", 4, 0.21),
    (3, "steamwebhelper", 1, 0.46),
    (5, "obs-ffmpeg-mux", 1, 0.2),
];

type Drive = (&'static str, &'static str, f64, bool, Option<f32>, &'static str);

const DISKS: [Drive; 4] = [
    ("nvme0n1", "Samsung SSD 990 PRO 1TB", 1000.0, false, Some(41.0), "/"),
    ("nvme1n1", "Crucial T500 2TB", 2000.0, false, Some(38.0), "/home"),
    ("nvme2n1", "WD_BLACK SN850X 4TB", 4000.0, false, Some(46.0), "/games"),
    ("sda", "Seagate IronWolf 8TB", 8000.0, true, None, "/backup"),
];

/// Smooth random movement around 1.0 that is the same every time.
fn wave(step: usize, seed: usize) -> f64 {
    let (t, s) = (step as f64, seed as f64);
    let slow = (t / 41.0 + s * 1.7).sin() * 0.16 + (t / 13.0 + s * 2.9).sin() * 0.12;
    let fast = ((t * 12.9898 + s * 78.233).sin() * 43758.547).fract() * 0.13;
    (1.0 + slow + fast).max(0.05)
}

fn bytes(gib: f64) -> u64 {
    (gib * GIB) as u64
}

fn frame(step: usize) -> Frame {
    let threads = THREADS as f64;
    // Blender renders one picture after the other, with a break in between.
    let work = |i: usize| match i {
        0 if step % 118 > 96 => 0.16,
        2 if step % 170 < 60 => 0.05,
        _ => 1.0,
    };
    let mut frame = Frame { seconds: 1.0, ..Frame::default() };
    let mut causes: Vec<Vec<(Cause, Rate)>> = vec![Vec::new(); DISKS.len()];
    for (i, (name, count, ram, load, vram, traffic, disk)) in APPS.into_iter().enumerate() {
        let now = wave(step, i) * work(i);
        // Disks are used in bursts of a few seconds.
        let dice = |seed: usize| (((step / 3 * 31 + i * 17 + seed) as f64).sin() * 43758.547).fract().abs();
        let burst = if dice(1) > 0.45 || step + 2 > LAST { 0.4 + dice(2) + 0.2 * now } else { 0.0 };
        let rate = Rate { read: traffic[0].max(0.0) * MB * burst, write: traffic[1] * MB * burst };
        if rate.sum() > 0.0 {
            causes[disk].push((Cause::App(i), rate));
        }
        frame.apps.push(App {
            key: name.into(),
            name: name.into(),
            kind: if traffic[0] < 0.0 { Kind::System } else { Kind::App },
            used: bytes(ram[0]),
            cached: bytes(ram[1]),
            swap: Some(bytes(ram[2])),
            zswap: 0,
            cpu: load[0] / 100.0 * threads * now,
            io: (traffic[0] >= 0.0).then(|| [((259, disk as u32), rate)].into()),
            vram: bytes(vram),
            gpu: load[1] * now,
            gpu_partly: false,
            pids: (0..count).map(|n| (2000 + 100 * i + 7 * n) as i32).collect(),
        });
    }
    frame.closed_used = bytes(0.06);
    frame.closed_swap = bytes(0.12);

    let apps = frame.apps.iter().map(|a| a.used).sum::<u64>() + frame.closed_used;
    let swap_used = frame.apps.iter().filter_map(|a| a.swap).sum::<u64>() + frame.closed_swap;
    let mut memory = Memory {
        total: bytes(30.86),
        cached: bytes(6.72),
        apps,
        zram: bytes(0.74),
        kernel: bytes(0.71),
        graphics: bytes(0.41),
        graphics_guessed: true,
        unassigned: bytes(0.22),
        cached_by_apps: frame.apps.iter().map(|a| a.cached).sum::<u64>() + bytes(0.4),
        swap_total: bytes(16.0),
        swap_used,
        ..Memory::default()
    };
    memory.used = memory.apps + memory.zram + memory.kernel + memory.graphics + memory.unassigned;
    memory.free = memory.total - memory.used - memory.cached;
    frame.check =
        Check { ram_assigned: 100.0 * (1.0 - memory.unassigned as f64 / (memory.total - memory.free) as f64), cpu_gap: 0.0 };
    frame.mem = Some(memory);

    let by_kernel = 0.006 * threads * wave(step, 90);
    let busy = frame.apps.iter().map(|a| a.cpu).sum::<f64>() + by_kernel;
    // The load moves between the threads, but they always add up to the total.
    let mut loads: Vec<f64> = (0..THREADS).map(|i| wave(step, 100 + i) - 0.45).collect();
    let sum: f64 = loads.iter().sum();
    loads.iter_mut().for_each(|l| *l = (*l / sum * busy).min(1.0));
    let core = |c: &[f64]| Core { threads: c.to_vec(), mhz: Some(4300 + (c[0] * 900.0) as u32) };
    frame.cpu = Cpu {
        busy: loads.iter().sum(),
        by_kernel,
        by_closed: 0.0,
        cores: loads.chunks(2).map(core).collect(),
        watts: Some(38.0 + 90.0 * busy / threads),
    };

    let gpu: f64 = frame.apps.iter().map(|a| a.gpu).sum();
    let vram: u64 = frame.apps.iter().map(|a| a.vram).sum();
    frame.gpus = vec![Gpu {
        name: "Graphics card".into(),
        percent: Some((gpu + 1.0).min(100.0) as u32),
        vram_used: Some(vram + bytes(0.44)),
        vram_total: Some(bytes(16.0)),
        vram_reserved: Some(bytes(0.35)),
        celsius: Some(61),
        watts: Some(60.0 + gpu as f32 * 2.1),
        fans: vec![1180, 1175],
        ..Gpu::default()
    }];
    let sensor = |name: &str, celsius: f64| Temperature {
        id: name.into(),
        name: name.into(),
        celsius: celsius as f32,
        limit: None,
        known: true,
    };
    frame.temperatures = [("CPU", 66.0), ("CPU die", 63.0), ("RAM 1", 44.0), ("RAM 2", 45.0), ("Chipset", 58.0), ("WLAN", 47.0)]
        .map(|(n, c)| sensor(n, c))
        .into();
    frame.fans = [("CPU", 1130), ("Case 1", 780), ("Case 2", 765), ("Case 3", 810)]
        .map(|(name, rpm)| Fan {
            id: name.into(),
            name: name.into(),
            rpm: (f64::from(rpm) * (0.97 + 0.03 * wave(step, 70))) as u32,
        })
        .into();
    for ((name, model, size, spins, celsius, _), mut causes) in DISKS.into_iter().zip(causes) {
        causes.sort_by(|a, b| b.1.sum().total_cmp(&a.1.sum()));
        let rate = causes.iter().fold(Rate::default(), |a, (_, b)| Rate { read: a.read + b.read, write: a.write + b.write });
        frame.disks.push(DiskUse {
            name: name.into(),
            model: Some(model.into()),
            size: (size * 1e9) as u64,
            spins,
            celsius,
            rate: Some(rate),
            busy: Some((rate.sum() / MB / 7.0).min(100.0)),
            small_work: Default::default(),
            causes,
        });
    }
    // Something large is downloaded now and then.
    let load = if step % 90 > 38 { 1.0 } else { 0.06 };
    let part = |seed: usize| (wave(step, seed) - 0.55).max(0.02) * MB;
    let connection = |id: &str, name: &str, mbit: Option<u32>, read: f64, write: f64| NetUse {
        id: id.into(),
        name: name.into(),
        mbit,
        rate: Some(Rate { read, write }),
    };
    frame.net = vec![
        connection("enp5s0", "LAN", Some(1000), 96.0 * load * part(200), 3.1 * part(201)),
        connection("wlan0", "WLAN", None, 0.4 * part(202), 0.2 * part(203)),
    ];
    frame
}

fn processes(frame: &Frame) -> Vec<ProcessUse> {
    let mut list = Vec::new();
    for (i, app) in frame.apps.iter().enumerate() {
        let large: Vec<(&str, f64)> = PROGRAMS
            .iter()
            .filter(|p| p.0 == i)
            .flat_map(|p| (0..p.2).map(move |n| (p.1, p.3 * (1.0 - 0.13 * n as f64))))
            .collect();
        let rest = 1.0 - large.iter().map(|p| p.1).sum::<f64>();
        let others = app.pids.len() - large.len().min(app.pids.len());
        for (n, pid) in app.pids.iter().enumerate() {
            let program = app.name.split(" · ").next().unwrap_or(&app.name);
            // The first process is the app itself, then its large programs, then small ones.
            let (name, share) = match n {
                0 if others <= 1 => (program, rest),
                0 => (program, rest * 0.8),
                n if n <= large.len() => large[n - 1],
                _ => (program, rest * 0.2 / (others - 1) as f64),
            };
            let part = |v: u64| (v as f64 * share) as u64;
            list.push(ProcessUse {
                pid: *pid,
                start: 0,
                program: name.into(),
                arguments: String::new(),
                app: app.key.clone(),
                used: part(app.used),
                cached: part(app.cached),
                swap: part(app.swap.unwrap_or(0)),
                cpu: Some(app.cpu * share),
                io: app.traffic().map(|r| Rate { read: r.read * share, write: r.write * share }),
            });
        }
    }
    list
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (w, h) = args[0].split_once('x').expect("a size such as 223x57");
    let (w, h) = (w.parse().unwrap(), h.parse().unwrap());
    let mut history = History::default();
    (0..LAST).for_each(|step| history.add(&frame(step), Duration::from_secs(1)));
    let mut now = frame(LAST);
    let processes = processes(&now);
    for app in &now.apps {
        let (first, vram) = (app.pids[0], app.vram);
        now.gpus[0].vram_by_pid.insert(first, vram);
        now.gpus[0].percent_by_pid.insert(first, app.gpu);
    }
    history.add(&now, Duration::from_secs(1));
    let places: BTreeMap<String, Vec<String>> = DISKS.iter().map(|d| (d.0.to_string(), vec![d.5.to_string()])).collect();
    let view = View::new(Update { frame: now, places, processes, every: Duration::from_secs(1) }, history);
    let mut ui = Ui::new(Config::default(), args.get(1).map(String::as_str));
    let mut canvas = ui.draw(Some(&view), None, w, h);
    for key in args.iter().skip(2) {
        let click = key.strip_prefix("click:").and_then(|at| at.split_once(','));
        let keys = match (click, key.as_str()) {
            (Some((x, y)), _) => vec![Key::Click(x.parse().unwrap(), y.parse().unwrap())],
            (_, "Tab") => vec![Key::Tab],
            (_, "Enter") => vec![Key::Enter],
            (_, "Down") => vec![Key::Down],
            (_, text) => text.chars().map(Key::Char).collect(),
        };
        for key in keys {
            ui.key(key, Some(&view));
            canvas = ui.draw(Some(&view), None, w, h);
        }
    }
    print!("{}", canvas.changes(None, true));
}
