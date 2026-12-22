//! The list: one line per app or process, the same columns for both.
use super::{Context, rate};
use crate::canvas::{Canvas, width};
use crate::theme::{Rgb, Theme, ramp};

pub const USED: usize = 0;
pub const CACHED: usize = 1;
pub const SWAP: usize = 2;
pub const CPU: usize = 3;
pub const GPU: usize = 4;
pub const VRAM: usize = 5;
pub const READ: usize = 6;
pub const WRITE: usize = 7;
pub const COLUMNS: usize = 8;

/// Title, unit, width of the bar, width of the number.
const SHAPES: [(&str, &str, i32, i32); COLUMNS] = [
    ("RAM used", "GiB", 20, 6),
    ("cached", "", 0, 7),
    ("swap", "", 0, 6),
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
    /// The app a process belongs to.
    pub note: String,
    pub color: Rgb,
    pub strong: bool,
    /// `None` means not known, which is something else than zero.
    pub values: [Option<f64>; COLUMNS],
    pub spark: Option<Vec<f64>>,
    /// A single process: its cached files are often shared with others, and the kernel counts
    /// swapping as disk traffic for it. Both are only estimates.
    pub process: bool,
}

impl Default for Row {
    fn default() -> Self {
        Row {
            key: String::new(),
            name: String::new(),
            note: String::new(),
            color: Rgb(0, 0, 0),
            strong: false,
            values: [Some(0.0); COLUMNS],
            spark: None,
            process: false,
        }
    }
}

impl Row {
    /// A line that is not an app.
    pub fn line(name: &str, color: Rgb) -> Row {
        Row { name: name.into(), color, ..Row::default() }
    }
}

pub struct Top {
    values: [f64; COLUMNS],
    spark: f64,
}

/// The highest value of each column, which the bars are compared with.
pub fn highest(rows: &[Row]) -> Top {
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
        USED | CACHED | SWAP | VRAM if value >= f64::from(1 << 30) * 0.005 => {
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

/// Bars and the small graph shrink before a number has to go.
fn places(x: i32, w: i32, gpu: bool, spark: bool) -> Vec<Place> {
    let sizes = [(1.0, 18), (0.7, 14), (0.5, 10), (0.35, 8), (0.0, 8), (0.0, 0)];
    let shape = |scale: f64, graph: i32| {
        let mut list = Vec::new();
        for (i, (.., bar, number)) in SHAPES.iter().enumerate() {
            if gpu || !matches!(i, GPU | VRAM) {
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
    let fits = sizes.iter().map(|(s, g)| shape(*s, *g)).find(|(_, gap, _)| *gap >= 3);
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
    title: &str,
    right: &str,
    sort: usize,
    rows: &[Row],
    selected: Option<&str>,
    rest: &Row,
    fixed: &[Row],
    total: &Row,
    top: &Top,
) {
    let t = x.t;
    let (left, y, w, h) = area;
    c.card(t, left, y, w, h, title, right, &t.main);
    let names = match w {
        w if rows.iter().any(|r| r.process) => w / 4,
        w if w >= 160 => 24,
        _ => 21,
    };
    let start = left + 4 + names;
    let spark = rows.iter().any(|r| r.spark.is_some());
    let places = places(start, w - names - 12, !x.v.frame.gpus.is_empty(), spark);
    for p in &places {
        let Some(column) = p.column else {
            let seconds = (p.bar * 2).min(x.v.history.len() as i32);
            let long = format!("CPU, last {seconds} s");
            c.put(p.x, y + 1, if width(&long) <= p.bar + 2 { &long } else { "history" }, t.label, false);
            continue;
        };
        let (name, unit, ..) = SHAPES[column];
        let sorted = column == sort;
        let name = if sorted { format!("{name} ▼") } else { name.to_string() };
        let color = if sorted { t.main[0] } else { t.label };
        if p.bar > 0 {
            c.put(p.x, y + 1, &name, color, sorted);
            if width(&name) + width(unit) < p.end - p.x {
                c.right(p.end, y + 1, unit, t.dim, false);
            }
        } else {
            c.right(p.end, y + 1, &name, color, sorted);
            if column == WRITE {
                c.put(p.end + 1, y + 1, unit, t.dim, false);
            }
        }
    }
    let mut line = y + 2;
    for (i, row) in rows.iter().enumerate() {
        let on = selected == Some(row.key.as_str());
        if on {
            c.fill(left + 1, line, w - 2, 1, t.main[1].mix(t.panel, 0.62));
        } else if i % 2 == 1 {
            c.fill(left + 1, line, w - 2, 1, t.row);
        }
        let ink = if row.strong || on { t.text } else { t.text.mix(t.label, 0.45) };
        one(c, t, row, &places, left, line, names, ink, Some(top));
        line += 1;
    }
    // The lines below stay at the bottom, however many apps there are.
    line = y + h - 3 - fixed.len() as i32;
    for (i, row) in [rest].into_iter().chain(fixed).enumerate() {
        // Striped like the rows above, so that the eye finds the way to the numbers.
        if i % 2 == 1 {
            c.fill(left + 1, line, w - 2, 1, t.row);
        }
        one(c, t, row, &places, left, line, names, t.label, None);
        line += 1;
    }
    for i in 1..w - 1 {
        c.fill(left + i, line, 1, 1, ramp(&t.main, f64::from(i) / f64::from(w)).mix(t.panel, 0.5));
    }
    c.put(left + 4, line, &total.name, t.text, true);
    for p in &places {
        if let Some(column) = p.column {
            let value = total.values[column].map_or("—".into(), |v| text(column, v, false));
            c.right(p.end, line, &value, t.text, true);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn one(c: &mut Canvas, t: &Theme, row: &Row, places: &[Place], left: i32, y: i32, names: i32, ink: Rgb, top: Option<&Top>) {
    c.put(left + 2, y, "●", row.color, false);
    let strong = row.strong && top.is_some();
    if row.note.is_empty() {
        c.clip(left + 4, y, &row.name, names - 1, ink, strong);
    } else {
        let end = c.clip(left + 4, y, &row.name, names - 20, ink, strong);
        let room = (left + 4 + names - end - 3).min(18);
        c.clip(left + 4 + names - 19, y, &row.note, room.max(17), t.label, false);
    }
    for p in places {
        let Some(column) = p.column else {
            if let Some(values) = &row.spark {
                let color = |share: f64| row.color.mix(t.panel, share);
                let top = top.map_or(1.0, |t| t.spark);
                c.graph(p.x, y, p.bar, 1, values, top, &[color(0.2), color(0.0)], color(0.6));
            }
            continue;
        };
        let value = row.values[column];
        if let (Some(top), true) = (top, p.bar > 0) {
            c.bar(t, p.x, y, p.bar, value.unwrap_or(0.0) / top.values[column], row.color);
        }
        let text = value.map_or("—".to_string(), |v| text(column, v, row.process || column == GPU));
        let quiet = text == "·" || text == "—";
        c.right(p.end, y, &text, if quiet { t.dim } else { ink }, false);
    }
}
