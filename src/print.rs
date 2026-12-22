//! The numbers once as plain text, for scripts and for checking.
use crate::Paths;
use crate::disk;
use crate::frame::{Cause, Frame};
use crate::sample::Sampler;
use std::io::{Result, Write};
use std::time::Duration;

fn gib(bytes: u64) -> String {
    format!("{:.2}", bytes as f64 / f64::from(1 << 30))
}

pub fn once(paths: Paths, out: &mut impl Write) -> Result<()> {
    let mut sampler = Sampler::new(paths);
    let before = sampler.take();
    std::thread::sleep(Duration::from_secs(1));
    let now = sampler.take();
    let frame = Frame::between(&before, &now);
    print(&frame, &disk::mounts(&sampler.paths), out)?;
    writeln!(out, "\nread in {:.1} ms, {} groups", now.took.as_secs_f64() * 1e3, now.groups.len())
}

fn print(frame: &Frame, mounts: &std::collections::BTreeMap<String, Vec<String>>, out: &mut impl Write) -> Result<()> {
    if let Some(m) = &frame.mem {
        writeln!(out, "RAM   {} GiB = used {} + cached {} + free {}", gib(m.total), gib(m.used), gib(m.cached), gib(m.free))?;
        writeln!(
            out,
            "      used = apps {} (closed ones {}) + zram {} + zswap {} + huge pages {} + kernel {} + graphics driver {}{} + unassigned {}",
            gib(m.apps),
            gib(frame.closed_used),
            gib(m.zram),
            gib(m.zswap),
            gib(m.huge),
            gib(m.kernel),
            if m.graphics_guessed { "~" } else { "" },
            gib(m.graphics),
            gib(m.unassigned)
        )?;
        writeln!(
            out,
            "      swap {} of {} GiB, cache with an app {}",
            gib(m.swap_used),
            gib(m.swap_total),
            gib(m.cached_by_apps)
        )?;
    }
    let threads = frame.cpu.threads().max(1) as f64;
    writeln!(
        out,
        "CPU   {:.1}% of {} cores, {} threads: kernel {:.1}%, closed apps {:.1}%, {} W",
        100.0 * frame.cpu.busy / threads,
        frame.cpu.cores.len(),
        threads,
        100.0 * frame.cpu.by_kernel / threads,
        100.0 * frame.cpu.by_closed / threads,
        frame.cpu.watts.map_or("—".into(), |w| format!("{w:.0}"))
    )?;
    for (i, core) in frame.cpu.cores.iter().enumerate() {
        let load: Vec<String> = core.threads.iter().map(|t| format!("{:3.0}%", t * 100.0)).collect();
        let end = if i % 4 == 3 || i + 1 == frame.cpu.cores.len() { "\n" } else { " |" };
        write!(out, "  {} {} {:>4} MHz{end}", i + 1, load.join(" "), core.mhz.unwrap_or(0))?;
    }
    writeln!(
        out,
        "check {:.1}% of the RAM in use has an owner, the two CPU totals differ by {:.2}%",
        frame.check.ram_assigned, frame.check.cpu_gap
    )?;
    for g in &frame.gpus {
        let owned: u64 = g.vram_by_pid.values().sum();
        writeln!(
            out,
            "GPU   {} {}% {}°C {:.0} W fans {:?}, VRAM {} of {} GiB + {} reserved, {} without an app",
            g.name,
            g.percent.unwrap_or(0),
            g.celsius.unwrap_or(0),
            g.watts.unwrap_or(0.0),
            g.fans,
            gib(g.vram_used.unwrap_or(0)),
            gib(g.vram_total.unwrap_or(0)),
            gib(g.vram_reserved.unwrap_or(0)),
            gib(g.vram_used.unwrap_or(0).saturating_sub(owned))
        )?;
    }
    let temps: Vec<String> =
        frame.temperatures.iter().filter(|t| t.known).map(|t| format!("{} {:.0}°", t.name, t.celsius)).collect();
    let fans: Vec<String> = frame.fans.iter().map(|f| format!("{} {}", f.name, f.rpm)).collect();
    writeln!(out, "TEMP  {}\nFANS  {}", temps.join(", "), fans.join(", "))?;
    for d in &frame.disks {
        let r = d.rate.unwrap_or_default();
        let who = d.causes.first().filter(|c| c.1.sum() > 1e4).map_or("idle".to_string(), |(cause, _)| match cause {
            Cause::App(i) => frame.apps[*i].name.clone(),
            Cause::Together(name) => name.clone(),
            Cause::Closed => "closed apps".into(),
            Cause::Unassigned => "unassigned".into(),
        });
        let place = mounts.get(&d.name).and_then(|m| m.first()).map_or("", |m| m);
        writeln!(
            out,
            "DISK  {:8} {:22} {:18} read {:7.1} write {:7.1} MB/s busy {:3.0}% {:>4} {}",
            d.name,
            d.model.as_deref().unwrap_or(""),
            place,
            r.read / 1e6,
            r.write / 1e6,
            d.busy.unwrap_or(0.0),
            d.celsius.map_or("—".into(), |c| format!("{c:.0}°")),
            who
        )?;
    }
    for n in &frame.net {
        let r = n.rate.unwrap_or_default();
        let speed = n.mbit.map_or(String::new(), |m| format!("{m} Mbit/s"));
        writeln!(out, "NET   {:14} {:10} {:12} in {:7.1} out {:7.1} MB/s", n.id, n.name, speed, r.read / 1e6, r.write / 1e6)?;
    }
    writeln!(
        out,
        "\n{:30} {:>7} {:>7} {:>7} {:>7} {:>7} {:>5} {:>6} {:>7} {:>7}",
        "APP", "used", "cached", "swap", "zswap", "CPU%", "GPU~", "VRAM", "read", "write"
    )?;
    let mut apps: Vec<_> = frame.apps.iter().collect();
    apps.sort_by_key(|a| std::cmp::Reverse(a.used));
    for a in apps.iter().take(24) {
        let io = a.traffic();
        let rate = |v: Option<f64>| v.map_or("—".to_string(), |v| format!("{:.1}", v / 1e6));
        writeln!(
            out,
            "{:30} {:>7} {:>7} {:>7} {:>7} {:7.1} {:5.0} {:>6} {:>7} {:>7}",
            a.name.chars().take(30).collect::<String>(),
            gib(a.used),
            gib(a.cached),
            a.swap.map_or("—".into(), gib),
            gib(a.zswap),
            100.0 * a.cpu / threads,
            a.gpu,
            gib(a.vram),
            rate(io.map(|i| i.read)),
            rate(io.map(|i| i.write))
        )?;
    }
    writeln!(out, "{} more apps", apps.len().saturating_sub(24))
}
