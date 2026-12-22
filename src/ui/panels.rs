//! The panels above the list.
use super::{Context, gib, rate};
use crate::canvas::{Canvas, Click, Part, app_name, width};
use crate::frame::{App, Cause, Core, DiskUse, Rate, SmallWork};
use crate::term::Key;
use crate::theme::{Rgb, Theme, ramp};

/// A panel whose title starts with the number that hides it.
fn block(c: &mut Canvas, t: &Theme, (left, y, w, h): (i32, i32, i32, i32), title: &str, right: &str, colors: &[Rgb]) {
    c.card(t, left, y, w, h, title, right, colors);
    let number = title.chars().next().unwrap_or(' ');
    c.put(left + 3, y, &number.to_string(), colors[0], true);
    c.click((left + 2, y, 3, 1), Click::Press(Key::Char(number)));
}

/// Colored apps on their own, everything else together, then the given parts.
fn parts(x: &Context, w: i32, total: f64, apps_total: f64, value: fn(&App) -> u64, extra: Vec<Part>) -> Vec<Part> {
    let colored = |a: &App| x.colors.contains_key(&a.key);
    // A marked app is taken out of the others, so that it can be seen here too.
    let marked = |a: &App| x.marked == Some(&a.key) && value(a) > 0;
    let mut own: Vec<&App> = x.v.frame.apps.iter().filter(|a| colored(a) || marked(a)).collect();
    own.sort_by_key(|a| (!colored(a), std::cmp::Reverse(value(a))));
    // Too small to see: part of "other apps".
    own.retain(|a| marked(a) || value(a) as f64 / total * f64::from(w) >= 0.6);
    let shown: f64 = own.iter().map(|a| value(a) as f64).sum();
    let mut list: Vec<Part> = own
        .iter()
        .map(|a| Part {
            name: a.name.clone(),
            long: a.name.clone(),
            value: value(a) as f64,
            color: x.color(&a.key),
            label: gib(value(a) as f64),
            app: Some(a.key.clone()),
        })
        .collect();
    let count = x.v.frame.apps.iter().filter(|a| value(a) > 0).count() - own.len();
    let mut others = part("other apps", (apps_total - shown).max(0.0), x.t.other);
    others.long = if count == 1 { "1 other app".into() } else { format!("{count} other apps") };
    list.push(others);
    list.extend(extra);
    list.retain(|p| p.value / total * f64::from(w) >= 0.3 || p.app.is_some());
    list
}

fn part(name: &str, value: f64, color: Rgb) -> Part {
    Part { name: name.into(), long: name.into(), value, color, label: gib(value), app: None }
}

#[allow(clippy::too_many_arguments)]
fn legend(c: &mut Canvas, x: &Context, left: i32, y: i32, w: i32, lines: i32, parts: &[Part], kind: &str) {
    let (mut at, mut line) = (left, 0);
    for p in parts {
        let long = width(&p.long) + width(&p.label) + 3;
        if at + long > left + w && at > left {
            at = left;
            line += 1;
        }
        if line >= lines {
            break;
        }
        c.put(at, y + line, "●", p.color, false);
        let end = c.clip(at + 2, y + line, &p.long, w - width(&p.label) - 3, x.t.label, false);
        let end = c.put(end + 1, y + line, &p.label, x.t.text, true);
        c.markable(p.mark(kind), (at, y + line, end - at, 1));
        at = end + 2;
    }
}

pub fn memory(c: &mut Canvas, x: &Context, left: i32, y: i32, w: i32, h: i32) {
    let t = x.t;
    let Some(m) = x.v.frame.mem else {
        block(c, t, (left, y, w, h), "1 Memory", "—", &t.memory);
        return;
    };
    let total = m.total as f64;
    block(c, t, (left, y, w, h), "1 Memory", &format!("{} GiB total   {} GiB free", gib(total), gib(m.free as f64)), &t.memory);
    let inside = |ram: u64, text: &str| if ram > 0 { format!("{} GiB {text}", gib(ram as f64)) } else { String::new() };
    // With zswap a part of the swap is still in RAM and the rest is not.
    let (first, second) = match m.zswap {
        0 => (inside(m.zram, "as zram"), String::new()),
        _ => (inside(m.zswapped, "in zswap"), inside(m.swap_used - m.zswapped, if m.zram > 0 { "elsewhere" } else { "on disk" })),
    };
    let big = [
        (m.used, "GiB used", ["by apps and system", ""], [t.memory[0], t.memory[1]]),
        (m.cached, "GiB cached", ["can be freed", ""], [t.memory[2].mix(t.text, 0.35), t.memory[2]]),
        (m.swap_used, "GiB in swap", [&first, &second], [t.swap[0], t.swap[1]]),
    ];
    let wide = w >= 106;
    let tall = h >= 14;
    // The names stand below the numbers if there is no room next to them.
    let top = if tall && wide { y + 2 } else { y + 1 };
    let places = [0, 38, 74].map(|at| left + 3 + at * w.max(111) / 111);
    for (i, (value, name, more, colors)) in big.into_iter().enumerate() {
        let i = i as i32;
        if wide {
            let at = places[i as usize];
            let end = c.digits(at, top, &gib(value as f64), colors);
            c.put(end + 1, top, name, t.text, true);
            for (line, text) in (top + 1..).zip(more) {
                c.clip(end + 1, line, text, left + w - 2 - end, t.label, false);
            }
            c.markable(name, (at - 1, top, end - at + 2 + width(name).max(width(more[0])), 3));
        } else {
            let at = left + 2 + i * (w - 3) / 3;
            c.digits(at, top, &gib(value as f64), colors);
            c.clip(at, top + 3, name, (w - 3) / 3 - 1, t.text, true);
            c.markable(name, (at, top, (w - 3) / 3 - 1, 4));
        }
    }
    let mut driver = part("graphics driver", m.graphics as f64, t.graphics);
    if m.graphics_guessed {
        driver.label.insert(0, '~');
    }
    let extra = vec![
        part("zram", m.zram as f64, t.zram),
        part("zswap", m.zswap as f64, t.zram),
        part("kernel", (m.kernel + m.huge) as f64, t.kernel),
        driver,
        part("unassigned", m.unassigned as f64, t.unassigned),
        part("cached", m.cached as f64, t.cached),
    ];
    let list = parts(x, w - 4, total, m.apps as f64, |a| a.used, extra);
    let bar = if tall { y + 6 } else { y + 5 };
    let high = if tall { 3 } else { 2 };
    c.markable("RAM free", (left + 2, bar, w - 4, high));
    c.stack(t, left + 2, bar, w - 4, high, &list, total, "RAM");
    if m.free as f64 / total * f64::from(w - 4) >= 6.0 {
        c.right(left + w - 3, bar, "free", t.label, true);
        c.right(left + w - 3, bar + 1, &gib(m.free as f64), t.label, false);
    }
    let text = if tall { y + 10 } else { bar + high };
    legend(c, x, left + 2, text, w - 4, y + h - 1 - text, &list, "RAM");
}

fn highest<'a>(x: &Context<'a>, value: fn(&App) -> f64) -> Option<&'a App> {
    x.v.frame.apps.iter().filter(|a| value(a) > 0.0).max_by(|a, b| value(a).total_cmp(&value(b)))
}

fn temperature(x: &Context, name: &str) -> Option<f32> {
    x.v.frame.temperatures.iter().find(|t| t.known && t.name == name).map(|t| t.celsius)
}

pub fn cpu(c: &mut Canvas, x: &Context, left: i32, y: i32, w: i32, h: i32) {
    let t = x.t;
    let cpu = &x.v.frame.cpu;
    let fastest = cpu.cores.iter().filter_map(|c| c.mhz).max();
    let facts = [
        fastest.map(|m| format!("{:.1} GHz", f64::from(m) / 1000.0)),
        temperature(x, "CPU").or(temperature(x, "CPU die")).map(|v| format!("{v:.0} °C")),
        Some(cpu.watts.map_or("— W".into(), |v| format!("{v:.0} W"))),
    ];
    block(c, t, (left, y, w, h), "2 CPU", &facts.into_iter().flatten().collect::<Vec<_>>().join("   "), &t.cpu);
    let side = if w >= 106 { 55 } else { (w * 6 / 10).max(34) };
    let graph = w - side - if w >= 106 { 8 } else { 5 };
    let values = x.v.history.last(graph * 2, |p| p.cpu);
    c.graph(left + 2, y + 2, graph, h - 3, &values, 100.0, &t.cpu_graph, t.track);
    c.markable("CPU graph", (left + 2, y + 1, graph, h - 2));
    let caption = format!("last {}, scale 0-100%", time(x.v.history.seconds(graph * 2)));
    c.put(left + 2, y + 1, if width(&caption) <= graph { &caption } else { "0-100%" }, t.dim, false);

    let right = left + w - side - 2;
    let percent = 100.0 * cpu.busy / x.threads();
    let end = c.digits(right, y + 1, &format!("{percent:.0}"), [t.cpu[0], t.cpu[2]]);
    let end = c.put(end, y + 1, "%", t.cpu[2], true) + 2;
    c.markable("CPU load", (right - 1, y + 1, end - right, 3));
    let room = left + w - 2 - end;
    c.clip(end, y + 1, &format!("of {} cores, {} threads", cpu.cores.len(), cpu.threads()), room, t.text, true);
    if let Some(top) = highest(x, |a| a.cpu) {
        let at = c.put(end, y + 2, "most: ", t.label, false);
        let text = format!("{} {:.0}%", top.name, 100.0 * top.cpu / x.threads());
        let last = c.clip(at, y + 2, &text, left + w - 2 - at, t.text, false);
        c.markable(app_name(&top.key), (at, y + 2, last - at, 1));
    }
    cores(c, x, right, y + 4, side, h - 5, &cpu.cores);
}

/// One line per core. With many cores several per line, and at last only colored squares.
fn cores(c: &mut Canvas, x: &Context, left: i32, y: i32, w: i32, h: i32, cores: &[Core]) {
    let t = x.t;
    let count = cores.len() as i32;
    let threads = cores.iter().map(|c| c.threads.len()).max().unwrap_or(1).max(1) as i32;
    let title = count < h;
    let (y, h) = if title { (y + 1, h - 1) } else { (y, h) };
    if count == 0 || h < 1 {
        return;
    }
    let columns = (count + h - 1) / h;
    let wide = (w - (columns - 1) * 2) / columns;
    let label = if wide >= 54 { 6 } else { 3 };
    let clock = if wide >= label + threads * 6 + 6 { 6 } else { 0 };
    let part = ((wide - label - clock) / threads).min(21);
    if part < 5 {
        for (i, load) in cores.iter().flat_map(|c| &c.threads).enumerate() {
            let i = i as i32;
            let color = if *load < 0.02 { t.track } else { ramp(&t.cpu, *load) };
            c.put(left + i % (w / 2) * 2, y + i / (w / 2), "■", color, false);
            c.markable(format!("thread {i}"), (left + i % (w / 2) * 2, y + i / (w / 2), 1, 1));
        }
        return;
    }
    let bar = if part >= 9 { (part - 7).min(13) } else { 0 };
    if title && columns == 1 {
        c.put(left, y - 1, if label == 6 { "Core" } else { "" }, t.dim, false);
        for i in 0..threads {
            let text = format!("thread {}", i + 1);
            c.put(left + label + i * part, y - 1, if part > 9 { &text } else { "" }, t.dim, false);
        }
        c.right(left + label + threads * part + clock, y - 1, if clock > 0 { "GHz" } else { "" }, t.dim, false);
    }
    for (i, core) in cores.iter().enumerate() {
        let i = i as i32;
        let (at, line) = (left + i / h * (wide + 2), y + i % h);
        c.markable(format!("core {i}"), (at - 1, line, (label + threads * part + clock).min(wide) + 2, 1));
        c.right(at + label - if label == 6 { 3 } else { 1 }, line, &(i + 1).to_string(), t.text, true);
        for (k, load) in core.threads.iter().enumerate() {
            let from = at + label + k as i32 * part;
            let on = (load * f64::from(bar)).round() as i32;
            for q in 0..bar {
                let color = if q < on { ramp(&t.cpu, f64::from(q) / f64::from((bar - 1).max(1))) } else { t.track };
                c.dot(from + q, line, '━', color, None);
            }
            c.right(from + if bar > 0 { bar + 5 } else { 4 }, line, &format!("{:.0}%", load * 100.0), t.text, false);
        }
        if clock > 0 {
            let text = core.mhz.map_or("—".into(), |m| format!("{:.2}", f64::from(m) / 1000.0));
            c.right(at + label + threads * part + clock, line, &text, t.label, false);
        }
    }
}

pub fn gpu(c: &mut Canvas, x: &Context, left: i32, y: i32, w: i32, h: i32) {
    let t = x.t;
    let Some(g) = x.v.frame.gpus.first() else { return };
    let watts = g.watts.map_or("— W".into(), |v| format!("{v:.0} W"));
    let celsius = g.celsius.map_or("— °C".into(), |v| format!("{v} °C"));
    block(c, t, (left, y, w, h), "3 GPU", &format!("{watts}   {celsius}"), &t.gpu);
    let tall = h >= 12;
    // In a very wide panel there is also more room for the name next to the graph.
    let graph = if w >= 60 { w - 29 - (w - 66).clamp(0, 12) } else { w - 15 };
    let values = x.v.history.last(graph * 2, |p| p.gpu);
    c.graph(left + 2, y + 1, graph, if tall { 4 } else { 3 }, &values, 100.0, &t.gpu_graph, t.track);
    c.markable("GPU graph", (left + 2, y + 1, graph, if tall { 4 } else { 3 }));
    let side = left + graph + if w >= 60 { 5 } else { 3 };
    let number = g.percent.map_or("—".to_string(), |v| v.to_string());
    let end = c.digits(side, y + 1, &number, [t.gpu[0], t.gpu[2]]);
    let end = c.put(end, y + 1, "%", t.gpu[2], true);
    c.markable("GPU load", (side - 1, y + 1, end - side + 2, 3));
    if tall
        && w >= 60
        && let Some(top) = highest(x, |a| a.gpu)
    {
        let at = c.put(side, y + 4, "most: ~ ", t.label, false);
        let last = c.clip(at, y + 4, &top.name, left + w - 1 - at, t.label, false);
        c.markable(app_name(&top.key), (at, y + 4, last - at, 1));
    }
    let (Some(used), Some(total)) = (g.vram_used, g.vram_total) else { return };
    let (used, total) = (used as f64, total as f64);
    let line = if tall { y + 6 } else { y + 4 };
    c.markable("VRAM", (left + 1, line, w - 2, 2));
    c.put(left + 2, line, "VRAM", t.text, true);
    c.right(left + w - 2, line, &format!("{} of {} GiB", gib(used), gib(total)), t.text, true);
    let apps: f64 = x.v.frame.apps.iter().map(|a| a.vram as f64).sum::<f64>().min(used);
    let extra =
        vec![part("unassigned", used - apps, t.unassigned), part("driver", g.vram_reserved.unwrap_or(0) as f64, t.kernel)];
    let list = parts(x, w - 4, total, apps, |a| a.vram, extra);
    c.stack(t, left + 2, line + 1, w - 4, 1, &list, total, "VRAM");
    legend(c, x, left + 2, line + 2, w - 4, y + h - 3 - line, &list, "VRAM");
}

/// Cold is blue, hot is red. `to` is the temperature that counts as hot.
fn heat(x: &Context, celsius: f64, to: f64) -> Rgb {
    ramp(&x.t.heat, (celsius - 30.0) / (to - 30.0))
}

pub fn sensors(c: &mut Canvas, x: &Context, left: i32, y: i32, w: i32, h: i32) {
    let t = x.t;
    let f = &x.v.frame;
    let wide = w >= 55;
    block(c, t, (left, y, w, h), if wide { "4 Temperatures" } else { "4 Temps" }, "", &t.temperatures);
    // In a very wide panel both bars grow.
    let more = (w / 2 - 38).max(0);
    let middle = left + if wide { 31 + more } else { w / 2 + 2 };
    c.put(middle - 1, y, " Fans ", t.text, true);
    c.markable("fans", (middle - 1, y, 6, 1));
    c.markable("fans", (middle - 1, y + 1, left + w - middle, h - 2));
    let top = if h >= 12 { y + 2 } else { y + 1 };
    let room = (y + h - 1 - top).max(0) as usize;

    // The order people look for things in. Sensors without a clear name only show up if
    // they were given one in the config file.
    let rank = |name: &str| {
        ["CPU", "CPU die", "GPU", "RAM", "Chipset", "WLAN", "LAN"].iter().rposition(|p| name.starts_with(p)).unwrap_or(9)
    };
    let named = |id: &str| x.config.names.contains_key(id);
    let mut list: Vec<(usize, String, f64, f64)> = f
        .temperatures
        .iter()
        .filter(|s| s.known || named(&s.id))
        .map(|s| {
            let hot = match rank(&s.name) {
                0 | 1 => 95.0,
                3 => 85.0,
                6 => 120.0,
                _ => 100.0,
            };
            (rank(&s.name), x.config.name(&s.id, &s.name), f64::from(s.celsius), hot)
        })
        .collect();
    let cards = f.gpus.iter().filter(|g| !g.inside).count();
    for (i, g) in f.gpus.iter().enumerate() {
        if let Some(v) = g.celsius {
            let name = match () {
                _ if g.inside && f.gpus.len() > 1 => "iGPU".into(),
                _ if cards > 1 => format!("GPU {}", i + 1),
                _ => "GPU".into(),
            };
            list.push((2, x.config.name(&format!("gpu{i}"), &name), f64::from(v), 90.0));
        }
    }
    list.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    let bar = if wide { 10 + more } else { 0 };
    for (i, (_, name, value, hot)) in list.iter().take(room).enumerate() {
        let line = top + i as i32;
        c.clip(left + 2, line, name, if wide { 8 } else { 7 }, t.label, false);
        for q in 0..bar {
            let at = 20.0 + f64::from(q) / f64::from(bar) * (hot - 20.0);
            c.dot(left + 11 + q, line, '━', if at <= *value { heat(x, at, *hot) } else { t.track }, None);
        }
        let (end, text) =
            if wide { (left + 28 + more, format!("{value:.0} °C")) } else { (middle - 3, format!("{value:.0}°")) };
        c.right(end, line, &text, t.text, true);
        c.markable(format!("temperature {name}"), (left + 1, line, end - left, 1));
    }

    let mut fans: Vec<(String, u32)> = f.fans.iter().map(|f| (x.config.name(&f.id, &f.name), f.rpm)).collect();
    for (i, g) in f.gpus.iter().enumerate() {
        for (k, rpm) in g.fans.iter().enumerate() {
            let name = if g.fans.len() > 1 { format!("GPU {}", k + 1) } else { "GPU".into() };
            fans.push((x.config.name(&format!("gpu{i}/fan{k}"), &name), *rpm));
        }
    }
    let fastest = fans.iter().map(|f| f.1).max().unwrap_or(0).max(1500);
    for (i, (name, rpm)) in fans.iter().take(room).enumerate() {
        let line = top + i as i32;
        c.clip(middle, line, name, 6, t.label, false);
        if wide {
            c.bar(t, middle + 7, line, w - 50 - more, f64::from(*rpm) / f64::from(fastest), t.fans);
        }
        let end = if wide { left + w - 6 } else { left + w - 2 };
        c.right(end, line, &rpm.to_string(), t.text, true);
        c.put(end + 1, line, if wide { "rpm" } else { "" }, t.dim, false);
        c.markable(format!("fan {name}"), (middle - 1, line, left + w - middle, 1));
    }
}

/// "CT2000T500SSD8" says little, "Crucial 2 TB" does.
fn disk_name(x: &Context, d: &DiskUse) -> String {
    let model = d.model.as_deref().unwrap_or(&d.name);
    let numbered = |p: &str| model.strip_prefix(p).is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit()));
    let maker = match model.split([' ', '_', '-']).next().unwrap_or(model) {
        _ if numbered("CT") => "Crucial".to_string(),
        _ if numbered("ST") => "Seagate".to_string(),
        "WDC" | "WD" => "WD".to_string(),
        word if word.len() > 3 && word.chars().all(|c| c.is_ascii_uppercase()) => {
            format!("{}{}", &word[..1], word[1..].to_ascii_lowercase())
        }
        word => word.chars().take(12).collect(),
    };
    let gb = d.size as f64 / 1e9;
    let size = if gb >= 950.0 { format!("{:.0} TB", gb / 1000.0) } else { format!("{gb:.0} GB") };
    x.config.name(&d.name, &format!("{maker} {size}{}", if d.spins { " HDD" } else { "" }))
}

/// The last part of where it is mounted.
fn place(x: &Context, d: &DiskUse) -> String {
    let Some(point) = x.v.places.get(&d.name).and_then(|p| p.first()) else { return String::new() };
    if point == "/" { "system".into() } else { point.rsplit('/').next().unwrap_or(point).to_string() }
}

/// The system disk first, disks with moving parts last.
fn sorted<'a>(x: &'a Context) -> Vec<&'a DiskUse> {
    let mut disks: Vec<&DiskUse> = x.v.frame.disks.iter().collect();
    disks.sort_by_key(|d| (place(x, d) != "system", d.spins, !x.v.places.contains_key(&d.name), d.name.clone()));
    disks
}

fn cause(x: &Context, cause: &Cause) -> (Rgb, String) {
    match cause {
        Cause::App(i) => {
            let app = &x.v.frame.apps[*i];
            (x.color(&app.key), app.name.clone())
        }
        Cause::Together(name) => (x.t.other, name.clone()),
        Cause::Closed => (x.t.other, "closed apps".into()),
        Cause::Unassigned => (x.t.unassigned, "unassigned".into()),
    }
}

fn total(x: &Context) -> Rate {
    let rates = x.v.frame.disks.iter().filter_map(|d| d.rate);
    rates.fold(Rate::default(), |a, b| Rate { read: a.read + b.read, write: a.write + b.write })
}

/// A length of time for the captions of graphs.
pub fn time(seconds: f64) -> String {
    if seconds < 600.0 { format!("{seconds:.0} s") } else { format!("{:.0} min", seconds / 60.0) }
}

/// Below this a disk counts as idle.
const QUIET: f64 = 5e4;

/// What a disk does while hardly any data moves.
fn quiet(d: &DiskUse) -> &'static str {
    match d.small_work {
        _ if d.busy.unwrap_or(0.0) < 1.0 => "idle",
        SmallWork::Trim => "TRIM",
        SmallWork::Saves => "small saves",
        SmallWork::Requests => "small requests",
    }
}

fn traffic(x: &Context, name: &str, count: i32, read: bool) -> Vec<f64> {
    let one = |r: &Rate| if read { r.read } else { r.write };
    x.v.history.last(count, |p| p.disks.get(name).map_or(0.0, one)).into_iter().map(|v| if v < QUIET { 0.0 } else { v }).collect()
}

pub fn disks(c: &mut Canvas, x: &Context, left: i32, y: i32, w: i32, h: i32) {
    let t = x.t;
    let sum = total(x);
    let right = format!("read {}   write {} MB/s", rate(sum.read), rate(sum.write));
    block(c, t, (left, y, w, h), "5 Disks", &right, &t.disks);
    let (name, place_w, graph) = match w {
        90.. => (20, 7, 11 + (w - 100).max(0) * 2 / 5),
        74.. => (17, 0, 6),
        _ => ((w - 28).min(17), 0, 0),
    };
    let read = left + 2 + name + place_w + 1;
    let write = read + graph + 6 + i32::from(graph > 0);
    let after = write + graph + 5;
    c.put(if graph > 0 { read } else { read + 1 }, y + 1, "read", t.disks[0], false);
    c.put(write, y + 1, "write", t.write, false);
    c.right(after + 6, y + 1, "busy", t.label, false);
    c.right(after + 12, y + 1, "temp", t.label, false);
    let who = after + if graph > 0 { 15 } else { 14 };
    // Too narrow for names, which the key "d" still shows.
    let room = left + w - 2 - who;
    c.put(who, y + 1, if room >= 7 { "most by" } else { "" }, t.label, false);
    for (i, d) in sorted(x).into_iter().take((h - 3).max(0) as usize).enumerate() {
        let line = y + 2 + i as i32;
        let r = d.rate.unwrap_or_default();
        let on = r.sum() > QUIET;
        c.markable(format!("disk {}", d.name), (left + 1, line, w - 2, 1));
        c.clip(left + 2, line, &disk_name(x, d), name, if on { t.text } else { t.label }, on);
        if place_w > 0 {
            c.right(read - 1, line, &place(x, d).chars().take(7).collect::<String>(), t.dim, false);
        }
        for (at, is_read, value, least, color) in [(read, true, r.read, 1e8, t.disks[0]), (write, false, r.write, 3e7, t.write)] {
            if graph > 0 {
                let values = traffic(x, &d.name, graph * 2, is_read);
                let top = values.iter().copied().fold(least, f64::max);
                c.graph(at, line, graph, 1, &values, top, &[color, color], t.track);
            }
            let text = if d.rate.is_some() { rate(value) } else { "—".into() };
            c.right(at + graph + 5, line, &text, if value > QUIET { t.text } else { t.dim }, true);
        }
        let busy = d.busy.map_or("—".into(), |b| format!("{b:.0}%"));
        c.right(after + 6, line, &busy, if d.busy.unwrap_or(0.0) >= 0.5 { t.text } else { t.dim }, false);
        match d.celsius {
            // Hard disks are made for 60 degrees or a little more, SSDs for far more.
            Some(v) => {
                let hot = if d.spins { 60.0 } else { 84.0 };
                c.right(after + 12, line, &format!("{v:.0}°"), heat(x, f64::from(v), hot), false);
            }
            None => c.right(after + 12, line, "—", t.dim, false),
        }
        if room < 7 {
            continue;
        }
        match d.causes.first().filter(|_| on) {
            Some((first, _)) => {
                let (color, text) = cause(x, first);
                c.put(who, line, "●", color, false);
                let last = c.clip(who + 2, line, &text, room - 2, t.text, false);
                if let Cause::App(i) = first {
                    c.markable(app_name(&x.v.frame.apps[*i].key), (who, line, last - who, 1));
                }
            }
            None => _ = c.clip(who, line, quiet(d), room, if quiet(d) == "idle" { t.dim } else { t.label }, false),
        }
    }
}

/// Instead of the list: every disk with larger graphs and everyone who causes traffic.
pub fn disk_details(c: &mut Canvas, x: &Context, area: (i32, i32, i32, i32)) {
    let t = x.t;
    let (left, y, w, h) = area;
    let sum = total(x);
    let right = format!("read {}   write {} MB/s", rate(sum.read), rate(sum.write));
    c.card(t, left, y, w, h, "Disks and who uses them", &right, &t.disks);
    let disks = sorted(x);
    if disks.is_empty() {
        return;
    }
    let each = ((h - 2) / disks.len() as i32).clamp(2, 12);
    // In a wide window there is more room for the places it is mounted at.
    let names = 26 + (w - 223).clamp(0, 120) / 6;
    let graph = (w - 74 - names) / 2;
    let (read, write) = (left + 4 + names, left + 14 + names + graph);
    let who = write + graph + 10;
    for (i, d) in disks.into_iter().take(((h - 2) / each) as usize).enumerate() {
        let line = y + 1 + i as i32 * each;
        if i % 2 == 1 {
            c.fill(left + 1, line, w - 2, each, t.row);
        }
        c.markable(format!("disk {}", d.name), (left + 1, line, w - 2, each));
        let r = d.rate.unwrap_or_default();
        c.clip(left + 2, line, &disk_name(x, d), names, t.text, true);
        let points = x.v.places.get(&d.name).map_or("not mounted".into(), |p| p.join(", "));
        c.clip(left + 2, line + 1, &points, names, t.label, false);
        if each >= 3 {
            let busy = d.busy.map_or("—".into(), |b| format!("{b:.0}%"));
            let warm = d.celsius.map_or("—".into(), |v| format!("{v:.0} °C"));
            c.clip(left + 2, line + 2, &format!("busy {busy}   {warm}"), names, t.label, false);
        }
        let high = (each - i32::from(each > 3)).max(1);
        let shows = [("read", read, true, r.read, 1e8, t.disks[0]), ("write", write, false, r.write, 3e7, t.write)];
        for (name, at, is_read, value, least, color) in shows {
            let values = traffic(x, &d.name, graph * 2, is_read);
            let top = values.iter().copied().fold(least, f64::max);
            c.graph(at, line, graph, high, &values, top, &[t.soft(color, 0.35), color], t.track);
            c.put(at + graph + 1, line, name, color, false);
            if each >= 2 {
                c.put(at + graph + 1, line + 1, &rate(value), if value > QUIET { t.text } else { t.dim }, true);
            }
        }
        let busy: Vec<_> = d.causes.iter().filter(|(_, r)| r.sum() > QUIET).collect();
        if busy.is_empty() {
            c.put(who, line, quiet(d), t.dim, false);
        }
        let room = (left + w - 2 - who - 24).clamp(8, 24);
        for (k, (who_, r)) in busy.into_iter().take(each as usize).enumerate() {
            let (color, text) = cause(x, who_);
            let line = line + k as i32;
            c.put(who, line, "●", color, false);
            c.clip(who + 2, line, &text, room, t.text, false);
            c.right(who + room + 9, line, &rate(r.read), t.disks[0], false);
            c.right(who + room + 16, line, &rate(r.write), t.write, false);
            if let Cause::App(i) = who_ {
                c.markable(app_name(&x.v.frame.apps[*i].key), (who, line, room + 16, 1));
            }
        }
    }
}

/// Totals only: the kernel does not count network traffic per app.
pub fn network(c: &mut Canvas, x: &Context, left: i32, y: i32, w: i32, h: i32) {
    let t = x.t;
    let net = &x.v.frame.net;
    block(c, t, (left, y, w, h), "6 Network", "MB/s", &t.network);
    if net.is_empty() {
        c.put(left + 2, y + 1, "not connected", t.dim, false);
        return;
    }
    let sum = net.iter().filter_map(|n| n.rate).fold(Rate::default(), Rate::plus);
    let known = net.iter().any(|n| n.rate.is_some());
    let text = |value: Option<f64>| value.map_or("—".to_string(), rate);
    let tall = h >= 12;
    let mut line = y + 1;
    for (is_in, name, high) in [(true, "download", if tall { 3 } else { 1 }), (false, "upload", if tall { 2 } else { 1 })] {
        let value = |r: Rate| if is_in { r.read } else { r.write };
        let color = if is_in { t.network[0] } else { t.network[2] };
        let values = x.v.history.last((w - 4) * 2, |p| value(p.net));
        let most = values.iter().copied().fold(0.0, f64::max);
        let end = c.put(left + 2, line, name, color, false);
        c.put(end + 1, line, &format!("highest {}", rate(most)), t.dim, false);
        c.right(left + w - 2, line, &text(known.then_some(value(sum))), t.text, true);
        c.graph(left + 2, line + 1, w - 4, high, &values, most.max(1e6), &[color, color], t.track);
        c.markable(name, (left + 1, line, w - 2, high + 1));
        line += high + 1;
    }
    for n in net.iter().take((y + h - 1 - line).max(0) as usize) {
        let room = w - 18;
        let name = x.config.name(&n.id, &n.name);
        let end = c.clip(left + 2, line, &name, room, t.label, false);
        let speed = n.mbit.map_or(String::new(), |m| match m {
            m if m >= 1000 => format!("{} Gbit", f64::from(m) / 1000.0),
            m => format!("{m} Mbit"),
        });
        if end + 1 + width(&speed) <= left + 2 + room {
            c.put(end + 1, line, &speed, t.dim, false);
        }
        for (at, arrow, value, color) in
            [(10, "↓", n.rate.map(|r| r.read), t.network[0]), (2, "↑", n.rate.map(|r| r.write), t.network[2])]
        {
            let quiet = value.is_none_or(|v| rate(v) == "·");
            let text = text(value);
            c.put(left + w - at - width(&text) - 2, line, arrow, color, false);
            c.right(left + w - at, line, &text, if quiet { t.dim } else { t.text }, true);
        }
        c.markable(format!("connection {}", n.id), (left + 1, line, w - 2, 1));
        line += 1;
    }
}
