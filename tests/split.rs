//! The rules for splitting totals, checked on made-up samples.
use exactop::apps::Kind;
use exactop::cgroup::{Group, GroupMem};
use exactop::disk::{Disk, Work};
use exactop::frame::{Cause, Frame, Rate, SmallWork};
use exactop::mem::MemInfo;
use exactop::parse::Bytes;
use exactop::sample::{AppName, Sample, Sampler};
use exactop::{Paths, Timed};
use std::time::{Duration, Instant};

const DISK: (u32, u32) = (8, 0);
const ZRAM: (u32, u32) = (253, 0);
const MB: u64 = 1_000_000;

struct Row {
    path: &'static str,
    id: u64,
    parent: Option<usize>,
    app: bool,
    cpu_ms: u64,
    ram: (u64, u64),
    written: Option<u64>,
}

fn row(path: &'static str, id: u64, parent: Option<usize>, app: bool, cpu_ms: u64, ram: (u64, u64), written: Option<u64>) -> Row {
    Row { path, id, parent, app, cpu_ms, ram, written }
}

fn sample(at: Instant, rows: &[Row], disk: u64) -> Sample {
    // Every group also swaps to compressed RAM, which must not show up as disk traffic.
    let bytes = |v: u64| Bytes { read: 0, write: v * MB };
    let timed = |v: u64| Timed { at, value: vec![(DISK, bytes(v)), (ZRAM, bytes(v * 3))] };
    let mut groups: Vec<Group> = rows
        .iter()
        .map(|r| Group {
            path: r.path.into(),
            id: r.id,
            parent: r.parent,
            mem: (!r.path.is_empty()).then_some(GroupMem {
                current: r.ram.0,
                cached: r.ram.1,
                swap: Some(r.ram.0 / 10),
                zswap: r.ram.0 / 50,
            }),
            cpu: Some(Timed { at, value: r.cpu_ms * 1000 }),
            io: r.written.map(timed),
            ..Group::default()
        })
        .collect();
    for i in 0..groups.len() {
        if let Some(p) = groups[i].parent {
            groups[p].children.push(i);
        }
    }
    let name = |r: &Row| r.app.then(|| AppName { key: r.path.into(), name: r.path.into(), kind: Kind::App });
    Sample {
        at,
        took: Duration::ZERO,
        mem: Some(MemInfo { total: 10_000, free: 1_000, cached: 3_000, anon: 4_000, kernel: 1_000, ..MemInfo::default() }),
        apps: rows.iter().map(name).collect(),
        groups,
        threads: Vec::new(),
        energy: None,
        disks: vec![Disk {
            name: "sda".into(),
            dev: DISK,
            model: None,
            size: 0,
            spins: false,
            celsius: None,
            work: Some(Timed { at, value: Work { bytes: Bytes { read: 0, write: disk * MB }, ..Work::default() } }),
        }],
        driver: 0,
        net: Vec::new(),
        temperatures: Vec::new(),
        fans: Vec::new(),
        gpus: Vec::new(),
    }
}

/// Two samples one second apart.
fn frame(before: &[Row], now: &[Row], disk: (u64, u64)) -> Frame {
    let start = Instant::now();
    Frame::between(&sample(start, before, disk.0), &sample(start + Duration::from_secs(1), now, disk.1))
}

fn cause(frame: &Frame, wanted: &Cause) -> f64 {
    frame.disks[0].causes.iter().find(|(c, _)| c == wanted).map_or(0.0, |(_, r)| r.write / MB as f64)
}

#[test]
fn a_new_app_counts_from_zero_and_a_closed_one_is_not_lost() {
    let before = [
        row("", 1, None, false, 9_000, (0, 0), Some(500)),
        row("/a.slice", 2, Some(0), false, 1_000, (5_000, 1_000), Some(100)),
        row("/a.slice/old", 3, Some(1), true, 400, (3_000, 0), Some(60)),
    ];
    let now = [
        row("", 1, None, false, 9_800, (0, 0), Some(540)),
        row("/a.slice", 2, Some(0), false, 1_700, (5_000, 1_000), Some(130)),
        row("/a.slice/new", 4, Some(1), true, 500, (3_500, 500), Some(10)),
    ];
    let f = frame(&before, &now, (500, 540));
    // 800 ms in total: 500 by the new app, 200 by the closed one, 100 by the kernel.
    let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-6, "{a} instead of {b}");
    near(f.cpu.busy, 0.8);
    near(f.apps[0].cpu, 0.5);
    near(f.cpu.by_closed, 0.2);
    near(f.cpu.by_kernel, 0.1);
    // 40 MB in total: 10 by the new app, 20 by the closed one, 10 without an owner.
    near(cause(&f, &Cause::App(0)), 10.0);
    near(f.apps[0].traffic().unwrap().write, 10e6);
    near(cause(&f, &Cause::Closed), 20.0);
    near(cause(&f, &Cause::Unassigned), 10.0);
    // 1000 bytes and 500 of cache are still charged to the closed app, and 150 of its swap.
    assert_eq!((f.apps[0].used, f.apps[0].cached, f.closed_used, f.closed_swap), (3_000, 500, 1_000, 150));
    assert_eq!((f.apps[0].zswap, f.closed_zswap), (70, 30));
    assert_eq!(f.mem.unwrap().cached_by_apps, 500 + 500);
}

#[test]
fn a_group_that_was_created_again_does_not_go_backwards() {
    let before = [row("", 1, None, false, 0, (0, 0), None), row("/app", 2, Some(0), true, 90_000, (0, 0), None)];
    let now = [row("", 1, None, false, 300, (0, 0), None), row("/app", 7, Some(0), true, 300, (0, 0), None)];
    assert!((frame(&before, &now, (0, 0)).apps[0].cpu - 0.3).abs() < 1e-6);
}

#[test]
fn a_disk_says_what_keeps_it_busy_without_moving_much() {
    let start = Instant::now();
    for (trim, flush, expected) in [(250, 70, SmallWork::Trim), (10, 70, SmallWork::Saves), (0, 0, SmallWork::Requests)] {
        let (mut before, mut now) = (sample(start, &[], 0), sample(start + Duration::from_secs(1), &[], 0));
        // What was done long ago does not matter.
        before.disks[0].work.as_mut().unwrap().value = Work { trim: 9_000, flush: 1_000, ..Work::default() };
        now.disks[0].work.as_mut().unwrap().value =
            Work { busy: 320, trim: 9_000 + trim, flush: 1_000 + flush, ..Work::default() };
        let disk = &Frame::between(&before, &now).disks[0];
        assert_eq!((disk.busy.unwrap().round(), disk.small_work), (32.0, expected));
    }
}

#[test]
fn services_without_own_disk_counters_are_never_idle() {
    let before = [
        row("", 1, None, false, 0, (0, 0), Some(0)),
        row("/system.slice", 2, Some(0), false, 0, (0, 0), Some(0)),
        row("/system.slice/x.service", 3, Some(1), true, 0, (0, 0), None),
    ];
    let now = [
        row("", 1, None, false, 0, (0, 0), Some(80)),
        row("/system.slice", 2, Some(0), false, 0, (0, 0), Some(80)),
        row("/system.slice/x.service", 3, Some(1), true, 0, (0, 0), None),
    ];
    let f = frame(&before, &now, (0, 80));
    assert!(f.apps[0].traffic().is_none(), "unknown must not be shown as zero");
    assert_eq!(f.disks[0].causes, vec![(Cause::Together("system services".into()), Rate { read: 0.0, write: 80e6 })]);
}

#[test]
fn traffic_of_a_slice_belongs_to_the_only_app_in_it() {
    let rows = |written: u64, second: bool| {
        let mut rows = vec![
            row("", 1, None, false, 0, (0, 0), Some(written)),
            row("/app-x.slice", 2, Some(0), false, 0, (0, 0), Some(written)),
            row("/app-x.slice/x@1.service", 3, Some(1), true, 0, (0, 0), None),
        ];
        if second {
            rows.push(row("/app-x.slice/y.service", 4, Some(1), true, 0, (0, 0), None));
        }
        rows
    };
    let all = Rate { read: 0.0, write: 80e6 };
    let f = frame(&rows(0, false), &rows(80, false), (0, 80));
    assert_eq!((f.apps.len(), f.apps[0].traffic()), (1, Some(all)));
    assert_eq!(f.disks[0].causes, vec![(Cause::App(0), all)]);
    // With two apps, or a second one until just now, nobody knows whose it is.
    for (before, now) in [(true, true), (true, false), (false, true)] {
        let f = frame(&rows(0, before), &rows(80, now), (0, 80));
        assert!(f.apps.iter().all(|a| a.traffic().is_none()));
        assert_eq!(f.disks[0].causes, vec![(Cause::Together("x".into()), all)]);
    }
}

#[test]
fn network_traffic_is_counted_per_connection() {
    let root = std::env::temp_dir().join(format!("exactop-net-{}", std::process::id()));
    let paths = Paths { proc: root.clone(), sys: root.clone() };
    let write = |name: &str, file: &str, text: &str| {
        let file = root.join("class/net").join(name).join(file);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    };
    let connection = |name: &str, kind: &str, carrier: &str, speed: &str, rx: u64, tx: u64| {
        write(name, "device/x", "");
        write(name, "uevent", &format!("{kind}INTERFACE={name}\n"));
        write(name, "carrier", carrier);
        write(name, "speed", speed);
        write(name, "statistics/rx_bytes", &rx.to_string());
        write(name, "statistics/tx_bytes", &tx.to_string());
    };
    connection("enp1s0", "", "0", "-1", 5, 5);
    connection("enp2s0", "", "1", "2500", 1000, 500);
    connection("wlan0", "DEVTYPE=wlan\n", "1", "", 9000, 9000);
    // A tunnel has no device behind it. What goes through it also goes through the others.
    write("tun0", "statistics/rx_bytes", "77");
    write("tun0", "carrier", "1");
    let start = Instant::now();
    let before = Sample { net: exactop::net::read(&paths), ..sample(start, &[], 0) };
    connection("enp2s0", "", "1", "2500", 3_000_001_000, 1_000_500);
    // It was plugged in again and counts from zero.
    connection("wlan0", "DEVTYPE=wlan\n", "1", "", 10, 10);
    let mut now = Sample { net: exactop::net::read(&paths), ..sample(start + Duration::from_secs(1), &[], 0) };
    std::fs::remove_dir_all(&root).unwrap();
    for (now, before) in now.net.iter_mut().zip(&before.net) {
        now.bytes.as_mut().unwrap().at = before.bytes.unwrap().at + Duration::from_secs(2);
    }
    let first = Frame::between(&sample(start, &[], 0), &before);
    assert!(first.net.iter().all(|n| n.rate.is_none()), "a single reading is no rate");
    let frame = Frame::between(&before, &now);
    let found: Vec<_> = frame.net.iter().map(|n| (n.name.as_str(), n.mbit, n.rate.unwrap())).collect();
    let rate = |read: f64, write: f64| Rate { read, write };
    assert_eq!(found, [("LAN 2", Some(2500), rate(1.5e9, 5e5)), ("WLAN", None, rate(0.0, 0.0))]);
}

#[test]
fn a_system_without_any_of_the_files_shows_nothing_instead_of_failing() {
    let nowhere = Paths { proc: "/nonexistent".into(), sys: "/nonexistent".into() };
    let mut sampler = Sampler::new(nowhere);
    let first = sampler.take();
    let f = Frame::between(&first, &sampler.take());
    assert!(f.mem.is_none() && f.apps.is_empty() && f.disks.is_empty() && f.temperatures.is_empty());
}
