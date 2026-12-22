//! How the list looks: one line per app or process, the same columns for both.
use super::panels::time;
use super::{Context, rate};
use crate::canvas::{Canvas, Click, width};
use crate::theme::{Rgb, Theme, ramp};

pub const USED: usize = 0;
pub const CACHED: usize = 1;
pub const SWAP: usize = 2;
/// Only shown on computers that use zswap.
pub const ZSWAP: usize = 3;
pub const CPU: usize = 4;
pub const GPU: usize = 5;
pub const VRAM: usize = 6;
pub const READ: usize = 7;
pub const WRITE: usize = 8;
pub const COLUMNS: usize = 9;
/// Sorting also works by name, which is no column with a number.
pub const NAME: usize = COLUMNS;

/// Title, unit, width of the bar, width of the number.
const SHAPES: [(&str, &str, i32, i32); COLUMNS] = [
    ("RAM used", "GiB", 20, 6),
    ("cached", "", 0, 7),
    ("swap", "", 0, 6),
    ("zswap", "", 0, 6),
    ("CPU", "", 12, 7),
    ("GPU", "", 6, 6),
    ("VRAM", "GiB", 12, 6),
    ("disk read", "", 0, 9),
    ("write", "MB/s", 0, 7),
];

#[derive(Clone, Debug)]
pub struct Row {
    pub key: String,
    pub name: String,
    /// The process ID, or how many processes there are.
    pub pid: String,
    /// Belongs to the app above.
    pub child: bool,
    /// The last one below its app.
    pub last: bool,
    /// Only shown when someone searches for it.
    pub minor: bool,
    pub color: Rgb,
    pub strong: bool,
    /// `None` means not known, which is something else than zero.
    pub values: [Option<f64>; COLUMNS],
    pub spark: Option<Vec<f64>>,
    /// A single process: its cached files are often shared with others, and the kernel counts
    /// swapping as disk traffic for it. Both are only estimates.
    pub process: bool,
    /// The column in which only a part can be seen.
    pub partly: Option<usize>,
}

impl Default for Row {
    fn default() -> Self {
        Row {
            key: String::new(),
            name: String::new(),
            pid: String::new(),
            child: false,
            last: false,
            minor: false,
            color: Rgb(0, 0, 0),
            strong: false,
            values: [Some(0.0); COLUMNS],
            spark: None,
            process: false,
            partly: None,
        }
    }
}

impl Row {
    /// A line that is not an app.
    pub fn line(name: &str, color: Rgb) -> Row {
        Row { name: name.into(), color, ..Row::default() }
    }

    /// The same line for something that is gone and needs nothing any more.
    pub fn ended(&self) -> Row {
        let (key, name, color) = (self.key.clone(), self.name.clone(), self.color);
        Row { key, name, color, pid: "ended".into(), child: self.child, ..Row::default() }
    }
}

/// What a list has besides its lines.
pub struct Around {
    pub title: &'static str,
    /// Whether the names need room for whole commands.
    pub wide: bool,
    /// Everything that is not on the screen.
    pub rest: Row,
    pub fixed: Vec<Row>,
    pub total: Row,
}

pub struct Top {
    values: [f64; COLUMNS],
    spark: f64,
}

/// The highest value of each column, which the bars are compared with.
pub fn highest<'a>(rows: impl Iterator<Item = &'a Row>) -> Top {
    let mut top = Top { values: [1e-9; COLUMNS], spark: 5.0 };
    for row in rows {
        for (top, value) in top.values.iter_mut().zip(row.values) {
            *top = top.max(value.unwrap_or(0.0));
        }
        top.spark = row.spark.iter().flatten().copied().fold(top.spark, f64::max);
    }
    top
}

fn text(column: usize, value: f64, guess: bool) -> String {
    let sign = if guess && matches!(column, CACHED | GPU | READ | WRITE) { "~" } else { "" };
    match column {
        CPU if value >= 0.05 => format!("{value:.1}%"),
        GPU if value >= 0.5 => format!("{sign}{value:.0}%"),
        READ | WRITE if rate(value) != "·" => format!("{sign}{}", rate(value)),
        USED | CACHED | SWAP | ZSWAP | VRAM if value >= f64::from(1 << 30) * 0.005 => {
            format!("{sign}{:.2}", value / f64::from(1 << 30))
        }
        _ => "·".into(),
    }
}

struct Place {
    /// `None` is the small graph.
    column: Option<usize>,
    x: i32,
    bar: i32,
    end: i32,
}

/// Bars and the small graph shrink before a number has to go, and grow with the window, so that
/// the list always fills it.
fn places(x: i32, w: i32, hidden: &[usize], spark: bool) -> Vec<Place> {
    let sizes = [(1.0, 18), (0.7, 14), (0.5, 10), (0.35, 8), (0.0, 8), (0.0, 0)];
    let shape = |scale: f64, graph: i32| {
        let mut list = Vec::new();
        for (i, (.., bar, number)) in SHAPES.iter().enumerate() {
            if !hidden.contains(&i) {
                let bar = (f64::from(*bar) * scale).round() as i32;
                list.push((Some(i), bar, bar + number + 1));
            }
            if i == CPU && graph > 0 && spark {
                list.push((None, graph, graph + 1));
            }
        }
        let used: i32 = list.iter().map(|l| l.2).sum();
        let gaps = list.len() as i32 - 1;
        (list, (w - used) / gaps, (w - used).clamp(gaps, gaps * 9))
    };
    let large = (11..=60).rev().map(|s| f64::from(s) / 10.0).map(|s| shape(s, (18.0 * s).round() as i32));
    let usual = sizes.iter().map(|(s, g)| shape(*s, *g));
    let fits = large.map(|s| (6, s)).chain(usual.map(|s| (3, s))).find(|(least, (_, gap, _))| gap >= least).map(|f| f.1);
    let (list, _, free) = fits.unwrap_or_else(|| shape(0.0, 0));
    let gaps = list.len() as i32 - 1;
    let mut used = x;
    list.into_iter()
        .enumerate()
        .map(|(i, (column, bar, wide))| {
            let at = used + free * i as i32 / gaps;
            used += wide;
            Place { column, x: at, bar, end: at + wide }
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
pub fn draw(
    c: &mut Canvas,
    x: &Context,
    area: (i32, i32, i32, i32),
    right: &str,
    sort: usize,
    rows: &[Row],
    around: &Around,
    top: &Top,
) {
    let t = x.t;
    let (left, y, w, h) = area;
    let Around { title, wide, rest, fixed, total } = around;
    c.card(t, left, y, w, h, title, right, &t.main);
    let names = match w {
        w if *wide => (w * 3 / 10).max(27),
        w if w >= 160 => 32 + (w - 223).max(0) / 12,
        _ => 27,
    };
    let start = left + 4 + names;
    let spark = rows.iter().any(|r| r.spark.is_some());
    let places = places(start, w - names - 12, &x.hidden(), spark);
    for p in &places {
        let Some(column) = p.column else {
            let long = format!("CPU, last {}", time(x.v.history.seconds(p.bar * 2)));
            let color = t.columns.map_or(t.label, |c| c[CPU]);
            c.put(p.x, y + 1, if width(&long) <= p.bar + 2 { &long } else { "history" }, color, false);
            continue;
        };
        let (name, unit, ..) = SHAPES[column];
        let sorted = column == sort;
        let name = if sorted { format!("{name} ▼") } else { name.to_string() };
        let color = t.columns.map_or(if sorted { t.main[0] } else { t.label }, |c| c[column]);
        if p.bar > 0 {
            c.click((p.x, y + 1, p.end - p.x, 1), Click::Sort(column));
            c.put(p.x, y + 1, &name, color, sorted);
            if width(&name) + width(unit) < p.end - p.x {
                c.right(p.end, y + 1, unit, t.dim, false);
            }
        } else {
            c.click((p.end - width(&name), y + 1, width(&name), 1), Click::Sort(column));
            c.right(p.end, y + 1, &name, color, sorted);
            if column == WRITE {
                c.put(p.end + 1, y + 1, unit, t.dim, false);
            }
        }
    }
    // Names go from A to Z, all numbers from the highest to the lowest.
    let (name, color) = if sort == NAME { ("name ▲", t.main[0]) } else { ("name", t.label) };
    let end = c.put(left + 4, y + 1, name, color, sort == NAME);
    c.click((left + 4, y + 1, end - left - 4, 1), Click::Sort(NAME));
    let mut line = y + 2;
    for row in rows {
        if (line - y) % 2 == 1 {
            c.fill(left + 1, line, w - 2, 1, t.row);
        }
        let ink = match row {
            r if r.pid == "ended" => t.dim,
            r if r.strong => t.text,
            r => t.text.mix(t.label, if r.child { 0.7 } else { 0.35 }),
        };
        one(c, t, row, &places, left, line, names, ink, Some(top));
        c.markable(line_name(&row.key), (left + 1, line, w - 2, 1));
        line += 1;
    }
    // The lines below stay at the bottom, however many apps there are.
    line = y + h - 3 - fixed.len() as i32;
    for row in [rest].into_iter().chain(fixed) {
        // Striped like the rows above, so that the eye finds the way to the numbers.
        if (line - y) % 2 == 1 {
            c.fill(left + 1, line, w - 2, 1, t.row);
        }
        if row.name.is_empty() {
            line += 1;
            continue;
        }
        one(c, t, row, &places, left, line, names, t.label, None);
        // Its number of apps changes, so the name alone would not do.
        let name = if line == y + h - 3 - fixed.len() as i32 { "the rest" } else { &row.name };
        c.markable(name, (left + 1, line, w - 2, 1));
        line += 1;
    }
    for i in 1..w - 1 {
        c.fill(left + i, line, 1, 1, ramp(&t.main, f64::from(i) / f64::from(w)).mix(t.panel, 0.5));
    }
    c.put(left + 4, line, &total.name, t.text, true);
    c.markable("total", (left + 1, line, w - 2, 1));
    for p in &places {
        if let Some(column) = p.column {
            let value = total.values[column].map_or("—".into(), |v| text(column, v, false));
            c.right(p.end, line, &value, t.text, true);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn one(c: &mut Canvas, t: &Theme, row: &Row, places: &[Place], left: i32, y: i32, names: i32, ink: Rgb, top: Option<&Top>) {
    let end = left + 2 + names;
    let at = if row.child {
        c.put(left + 4, y, if row.last { "└" } else { "├" }, row.color, false);
        left + 6
    } else {
        c.put(left + 2, y, "●", row.color, false);
        left + 4
    };
    let room = end - at - if row.pid.is_empty() { 0 } else { width(&row.pid) + 1 };
    c.clip(at, y, &row.name, room, ink, row.strong && top.is_some());
    c.right(end, y, &row.pid, if row.pid.parse::<u32>().is_ok() { t.label.mix(t.dim, 0.5) } else { t.dim }, false);
    for p in places {
        let Some(column) = p.column else {
            if let Some(values) = &row.spark {
                let color = |share: f64| t.soft(t.columns.map_or(row.color, |c| c[CPU]), share);
                let top = top.map_or(1.0, |t| t.spark);
                c.graph(p.x, y, p.bar, 1, values, top, &[color(0.2), color(0.0)], color(0.6));
            }
            continue;
        };
        let value = row.values[column];
        let mut text = value.map_or("—".to_string(), |v| text(column, v, row.process || column == GPU));
        let quiet = text == "·" || text == "—";
        if row.partly == Some(column) && !quiet {
            text.insert(0, '~');
        }
        if let (Some(top), true) = (top, p.bar > 0) {
            let color = t.columns.map_or(row.color, |c| if row.child { t.soft(c[column], 0.3) } else { c[column] });
            // What is too little for a number is too little for a bar.
            let share = if quiet { 0.0 } else { value.unwrap_or(0.0) / top.values[column] };
            c.bar(t, p.x, y, p.bar, share, color);
        }
        c.right(p.end, y, &text, if quiet { t.dim } else { ink }, false);
    }
}

/// The name a line of the list is marked with.
pub fn line_name(key: &str) -> String {
    format!("line {key}")
}

/// Shows on the right border which part of the list is on the screen.
pub fn scrollbar(c: &mut Canvas, t: &Theme, area: (i32, i32, i32, i32), room: usize, scroll: usize, lines: usize) {
    let part = |n: usize| (n * room) as f64 / lines as f64;
    let size = (part(room).round() as i32).max(1);
    let from = (part(scroll).round() as i32).min(room as i32 - size);
    for i in 0..room {
        let to = (i * lines / room).saturating_sub(room / 2);
        c.click((area.0 + area.2 - 1, area.1 + 2 + i as i32, 1, 1), Click::Scroll(to));
    }
    for i in 0..size {
        c.dot(area.0 + area.2 - 1, area.1 + 2 + from + i, '┃', t.text, None);
    }
}
