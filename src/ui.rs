//! What is on the screen and which key does what.
mod panels;
mod table;

use crate::canvas::{Canvas, width};
use crate::collect::{Places, ProcessUse, Wanted};
use crate::config::Config;
use crate::frame::{App, Cause, Frame, Rate};
use crate::history::{AppPoint, History};
use crate::term::Key;
use crate::theme::{Rgb, Theme, ramp};
use std::collections::HashMap;
use std::time::{Duration, Instant};
use table::{CACHED, COLUMNS, CPU, GPU, READ, Row, SWAP, USED, VRAM, WRITE};

/// Everything known at one moment. Freezing the screen keeps a copy of it.
#[derive(Clone)]
pub struct View {
    pub frame: Frame,
    pub history: History,
    pub processes: Option<(Wanted, Vec<ProcessUse>)>,
    pub places: Places,
    pub taken: Instant,
}

#[derive(Clone, Debug, PartialEq)]
enum Mode {
    Apps,
    App(String),
    Processes,
    Disks,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Nothing,
    Freeze,
    Quit,
}

pub struct Ui {
    config: Config,
    themes: Vec<Theme>,
    theme: usize,
    problem: Option<String>,
    mode: Mode,
    help: bool,
    /// The column the list is sorted by.
    sort: usize,
    filter: String,
    typing: bool,
    selected: Option<String>,
    scroll: usize,
    /// Keys in the order they were sorted last, and when that was.
    order: Vec<String>,
    sorted: Option<Instant>,
    /// Keys in the list on the screen.
    listed: Vec<String>,
    page: usize,
    colors: HashMap<String, usize>,
    colored: Option<Instant>,
}

/// Rows only change places this often, so that the list can be read.
const CALM: Duration = Duration::from_secs(5);

const SMALLEST: (i32, i32) = (110, 32);

pub fn gib(bytes: f64) -> String {
    format!("{:.1}", bytes / f64::from(1 << 30))
}

pub fn rate(bytes: f64) -> String {
    match bytes {
        b if b < 5e4 => "·".into(),
        b if b < 1e7 => format!("{:.1}", b / 1e6),
        b => format!("{:.0}", b / 1e6),
    }
}

/// What the panels need to draw.
struct Context<'a> {
    t: &'a Theme,
    v: &'a View,
    config: &'a Config,
    colors: &'a HashMap<String, usize>,
}

impl Context<'_> {
    fn color(&self, key: &str) -> Rgb {
        self.colors.get(key).map_or(self.t.other, |i| self.t.apps[*i])
    }

    fn app(&self, key: &str) -> Option<&App> {
        self.v.frame.apps.iter().find(|a| a.key == key)
    }

    fn threads(&self) -> f64 {
        self.v.frame.cpu.threads().max(1) as f64
    }
}

impl Ui {
    pub fn new(config: Config, theme: Option<&str>) -> Ui {
        let (themes, problems) = Theme::all(config.themes().as_deref());
        let wanted = theme.or(config.theme.as_deref());
        let found = wanted.and_then(|w| themes.iter().position(|t| t.name.eq_ignore_ascii_case(w)));
        let unknown = wanted.filter(|_| found.is_none()).map(|w| format!("there is no theme \"{w}\""));
        Ui {
            config,
            themes,
            theme: found.unwrap_or(0),
            problem: problems.into_iter().next().or(unknown),
            mode: Mode::Apps,
            help: false,
            sort: USED,
            filter: String::new(),
            typing: false,
            selected: None,
            scroll: 0,
            order: Vec::new(),
            sorted: None,
            listed: Vec::new(),
            page: 1,
            colors: HashMap::new(),
            colored: None,
        }
    }

    pub fn theme_names(&self) -> Vec<&str> {
        self.themes.iter().map(|t| t.name.as_str()).collect()
    }

    pub fn wanted(&self) -> Wanted {
        match &self.mode {
            Mode::App(key) => Wanted::App(key.clone()),
            Mode::Processes => Wanted::All,
            _ => Wanted::Nothing,
        }
    }

    fn go(&mut self, mode: Mode) {
        self.selected = match (&self.mode, &mode) {
            (Mode::App(key), Mode::Apps) => Some(key.clone()),
            _ => None,
        };
        self.mode = mode;
        self.scroll = 0;
        self.sorted = None;
        self.filter.clear();
        self.typing = false;
    }

    fn select(&mut self, step: i64) {
        let last = self.listed.len() as i64 - 1;
        let now = self.selected.as_ref().and_then(|s| self.listed.iter().position(|k| k == s));
        let next = match now {
            Some(i) => i as i64 + step,
            None if step > last => last,
            None => 0,
        };
        self.selected = self.listed.get(next.clamp(0, last.max(0)) as usize).cloned();
    }

    pub fn key(&mut self, key: Key, view: Option<&View>) -> Action {
        self.problem = None;
        if key == Key::Quit {
            return Action::Quit;
        }
        if self.typing {
            match key {
                Key::Char(c) => self.filter.push(c),
                Key::Backspace => _ = self.filter.pop(),
                Key::Enter | Key::Down => self.typing = false,
                Key::Esc => {
                    self.filter.clear();
                    self.typing = false;
                }
                _ => {}
            }
            self.scroll = 0;
            return Action::Nothing;
        }
        if self.help && key != Key::Char('q') {
            self.help = false;
            return Action::Nothing;
        }
        let page = self.page as i64;
        match key {
            Key::Char('q') => return Action::Quit,
            Key::Char(' ') => return Action::Freeze,
            Key::Char('?') => self.help = true,
            Key::Char('/') if self.mode != Mode::Disks => self.typing = true,
            Key::Char('d') => self.go(if self.mode == Mode::Disks { Mode::Apps } else { Mode::Disks }),
            Key::Tab => self.go(if self.mode == Mode::Processes { Mode::Apps } else { Mode::Processes }),
            Key::Char('s') => {
                let gpu = view.is_none_or(|v| !v.frame.gpus.is_empty());
                self.sort = (self.sort + 1) % COLUMNS;
                while !gpu && matches!(self.sort, GPU | VRAM) {
                    self.sort += 1;
                }
                self.sorted = None;
            }
            Key::Char('t') => {
                self.theme = (self.theme + 1) % self.themes.len();
                if let Err(e) = self.config.save_theme(&self.themes[self.theme].name) {
                    self.problem = Some(format!("the theme could not be saved: {e}"));
                }
            }
            Key::Enter => {
                let key = self.selected.clone().or_else(|| self.listed.first().cloned());
                let process = |(_, list): &(Wanted, Vec<ProcessUse>)| {
                    list.iter().find(|p| Some(p.pid.to_string()) == key).map(|p| p.app.clone())
                };
                let app = match self.mode {
                    Mode::Apps => key.clone(),
                    Mode::Processes => view.and_then(|v| v.processes.as_ref().and_then(process)),
                    _ => None,
                };
                if let Some(app) = app {
                    self.go(Mode::App(app));
                }
            }
            Key::Esc if !self.filter.is_empty() => self.filter.clear(),
            Key::Esc if self.selected.is_some() && self.mode != Mode::Disks && !matches!(self.mode, Mode::App(_)) => {
                self.selected = None;
                self.scroll = 0;
            }
            Key::Esc => self.go(Mode::Apps),
            Key::Up => self.select(-1),
            Key::Down => self.select(1),
            Key::PageUp => self.select(-page),
            Key::PageDown => self.select(page),
            Key::Home => self.select(-1_000_000),
            Key::End => self.select(1_000_000),
            _ => {}
        }
        Action::Nothing
    }

    /// The seven most noticeable apps get a color each and keep it as long as they stay
    /// near the top, so that a color never changes its meaning without need.
    fn choose_colors(&mut self, view: &View) {
        if self.colored.is_some_and(|at| at.elapsed() < CALM) {
            return;
        }
        self.colored = Some(Instant::now());
        let f = &view.frame;
        let ram = f.mem.map_or(1.0, |m| m.total as f64);
        let vram = f.gpus.iter().filter_map(|g| g.vram_total).sum::<u64>().max(1) as f64;
        let threads = f.cpu.threads().max(1) as f64;
        let score = |a: &App| {
            let parts = [
                a.used as f64 / ram * 2.0,
                a.cpu / threads * 1.7,
                a.vram as f64 / vram * 1.5,
                a.traffic().map_or(0.0, Rate::sum) / 3e9,
            ];
            parts.into_iter().fold(0.0, f64::max)
        };
        let mut ranked: Vec<(f64, &str)> = f.apps.iter().map(|a| (score(a), a.key.as_str())).collect();
        ranked.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(b.1)));
        self.colors.retain(|key, _| ranked.iter().take(11).any(|(_, k)| k == key));
        for (_, key) in ranked.iter().take(7) {
            let free = (0..7).find(|slot| !self.colors.values().any(|s| s == slot));
            if let (Some(slot), false) = (free, self.colors.contains_key(*key)) {
                self.colors.insert((*key).to_string(), slot);
            }
        }
    }

    pub fn draw(&mut self, view: Option<&View>, frozen: Option<Duration>, w: i32, h: i32) -> Canvas {
        let t = self.themes[self.theme].clone();
        let mut c = Canvas::new(w, h, &t);
        let message = match view {
            _ if w < SMALLEST.0 || h < SMALLEST.1 => {
                Some(format!("exactop needs {}x{} characters, this window has {w}x{h}", SMALLEST.0, SMALLEST.1))
            }
            None => Some("reading the first values".to_string()),
            _ => None,
        };
        let (None, Some(v)) = (&message, view) else {
            let text = message.unwrap_or_default();
            c.clip(((w - width(&text)) / 2).max(0), h / 2, &text, w, t.text, true);
            return c;
        };
        if frozen.is_none() || self.colors.is_empty() {
            self.choose_colors(v);
        }
        let colors = self.colors.clone();
        let config = self.config.clone();
        let x = Context { t: &t, v, config: &config, colors: &colors };
        self.header(&mut c, &x, frozen);

        let (first, second) = if h >= 50 { (14, 12) } else { (11, 9) };
        let half = (w - 1) / 2;
        panels::memory(&mut c, &x, 0, 1, half, first);
        panels::cpu(&mut c, &x, half + 1, 1, w - half - 1, first);
        let y = 1 + first;
        let gpu = if v.frame.gpus.is_empty() { 0 } else { (w * 66 / 223).max(32) };
        let temps = if w >= 180 { 57 } else { 30 };
        let at = if gpu > 0 { gpu + 1 } else { 0 };
        if gpu > 0 {
            panels::gpu(&mut c, &x, 0, y, gpu, second);
        }
        panels::sensors(&mut c, &x, at, y, temps, second);
        panels::disks(&mut c, &x, at + temps + 1, y, w - at - temps - 1, second);

        let y = y + second;
        let area = (0, y, w, h - 1 - y);
        match self.mode.clone() {
            Mode::Apps => self.apps(&mut c, &x, area, frozen.is_some()),
            Mode::Processes => self.processes(&mut c, &x, area, frozen.is_some(), None),
            Mode::App(key) => self.details(&mut c, &x, area, frozen.is_some(), &key),
            Mode::Disks => {
                self.listed.clear();
                panels::disk_details(&mut c, &x, area);
            }
        }
        self.footer(&mut c, &t, frozen.is_some());
        if self.help {
            help(&mut c, &t);
        }
        c
    }

    fn header(&self, c: &mut Canvas, x: &Context, frozen: Option<Duration>) {
        let t = x.t;
        for i in 0..c.w {
            c.fill(i, 0, 1, 1, ramp(&t.main, f64::from(i) / f64::from(c.w)));
        }
        c.put(2, 0, "exactop", t.header, true);
        let late = x.v.taken.elapsed().as_secs();
        let state = match frozen {
            Some(time) => format!("❚❚ frozen for {} s, still recording", time.as_secs()),
            None if late > 3 => format!("● no new data for {late} s"),
            None => "● live   every 1 s".to_string(),
        };
        c.put(12, 0, &state, t.header, frozen.is_some() || late > 3);
        if let Some(m) = &x.v.frame.mem {
            let left = gib(m.unassigned as f64);
            let text = format!("{:.0}% of used RAM assigned   {left} GiB unassigned", x.v.frame.check.ram_assigned);
            c.right(c.w - 2, 0, &text, t.header, false);
        }
    }

    fn footer(&self, c: &mut Canvas, t: &Theme, frozen: bool) {
        let y = c.h - 1;
        if self.typing {
            let end = c.put(2, y, " / ", t.on(t.main[1], t.ink), true);
            c.shade(2, y, 3, t.main[1]);
            let end = c.put(end + 1, y, &self.filter, t.text, true);
            let end = c.put(end, y, "▏", t.main[0], false);
            c.put(end + 3, y, "Enter keeps the search, Esc clears it", t.label, false);
            return;
        }
        let theme = if c.w >= 140 { format!("theme: {}", t.name) } else { "theme".into() };
        let back = match self.mode {
            Mode::App(_) | Mode::Disks | Mode::Processes => Some(("Esc", "back")),
            Mode::Apps if self.selected.is_some() || !self.filter.is_empty() => Some(("Esc", "clear")),
            Mode::Apps => None,
        };
        let open = matches!(self.mode, Mode::Apps | Mode::Processes).then_some(("Enter", "open app"));
        let keys = [
            Some(("Space", if frozen { "continue" } else { "freeze" })),
            open,
            back,
            Some(("Tab", if self.mode == Mode::Processes { "apps" } else { "processes" })),
            (self.mode != Mode::Disks).then_some(("/", "search")),
            (self.mode != Mode::Disks).then_some(("s", "sort")),
            Some(("d", if self.mode == Mode::Disks { "apps" } else { "disks" })),
            Some(("t", theme.as_str())),
            Some(("?", "help")),
            Some(("q", "quit")),
        ];
        let mut x = 2;
        for (key, text) in keys.into_iter().flatten() {
            let end = c.put(x, y, &format!(" {key} "), t.on(t.main[1], t.ink), true);
            c.shade(x, y, end - x, t.main[1]);
            x = c.put(end + 1, y, text, t.label, false) + 3;
        }
        if let Some(problem) = &self.problem {
            c.clip(x, y, problem, c.w - x - 1, t.heat[4], true);
        }
    }

    /// Sorts rarely, and not at all while something is selected.
    fn arrange(&mut self, rows: &mut [Row], frozen: bool) {
        let due = self.sorted.is_none_or(|at| at.elapsed() >= CALM && self.selected.is_none() && !frozen);
        if due {
            let by = self.sort;
            rows.sort_by(|a, b| b.values[by].unwrap_or(-1.0).total_cmp(&a.values[by].unwrap_or(-1.0)).then(a.key.cmp(&b.key)));
            self.order = rows.iter().map(|r| r.key.clone()).collect();
            self.sorted = Some(Instant::now());
            return;
        }
        let places: HashMap<&str, usize> = self.order.iter().enumerate().map(|(i, k)| (k.as_str(), i)).collect();
        rows.sort_by_key(|r| places.get(r.key.as_str()).copied().unwrap_or(usize::MAX));
    }

    /// Draws the rows that fit and puts the rest into one line, so that the sum stays right.
    #[allow(clippy::too_many_arguments)]
    fn table(
        &mut self,
        c: &mut Canvas,
        x: &Context,
        area: (i32, i32, i32, i32),
        frozen: bool,
        title: &str,
        mut rows: Vec<Row>,
        rest: Row,
        fixed: Vec<Row>,
        total: Row,
    ) {
        self.arrange(&mut rows, frozen);
        let top = table::highest(&rows);
        let filter = self.filter.to_lowercase();
        let (rows, hidden): (Vec<Row>, Vec<Row>) = rows.into_iter().partition(|r| r.name.to_lowercase().contains(&filter));
        self.listed = rows.iter().map(|r| r.key.clone()).collect();
        // Two borders, the titles, the line for the rest and the total.
        let room = (area.3 - 5 - fixed.len() as i32).max(1) as usize;
        self.page = room;
        if let Some(at) = self.selected.as_ref().and_then(|s| self.listed.iter().position(|k| k == s)) {
            self.scroll = self.scroll.clamp((at + 1).saturating_sub(room), at);
        }
        self.scroll = self.scroll.min(rows.len().saturating_sub(room));
        let mut rest = rest;
        let shown = self.scroll..(self.scroll + room).min(rows.len());
        let others = rows.iter().enumerate().filter(|(i, _)| !shown.contains(i)).map(|(_, r)| r).chain(&hidden);
        let mut count = 0;
        for row in others {
            count += 1;
            for (sum, value) in rest.values.iter_mut().zip(row.values) {
                *sum = sum.map(|s| s + value.unwrap_or(0.0));
            }
        }
        if count > 0 {
            let kind = if self.scroll == 0 && self.sort == USED && hidden.is_empty() { "smaller" } else { "other" };
            rest.name = format!("{count} {kind} {}", rest.name);
        } else {
            rest.name = "closed".into();
        }
        let right = if self.filter.is_empty() {
            "bars compare with the biggest in the column".to_string()
        } else {
            format!("only names with \"{}\"", self.filter)
        };
        let selected = self.selected.clone();
        table::draw(c, x, area, title, &right, self.sort, &rows[shown], selected.as_deref(), &rest, &fixed, &total, &top);
    }

    fn apps(&mut self, c: &mut Canvas, x: &Context, area: (i32, i32, i32, i32), frozen: bool) {
        let f = &x.v.frame;
        let t = x.t;
        let mem = f.mem.unwrap_or_default();
        let rows = f.apps.iter().map(|a| {
            let io = a.traffic();
            Row {
                key: a.key.clone(),
                name: a.name.clone(),
                color: x.color(&a.key),
                strong: x.colors.contains_key(&a.key),
                spark: Some(x.v.history.app(&a.key, 64, |p| p.cpu)),
                values: [
                    Some(a.used as f64),
                    Some(a.cached as f64),
                    a.swap.map(|s| s as f64),
                    Some(100.0 * a.cpu / x.threads()),
                    Some(a.gpu),
                    Some(a.vram as f64),
                    io.map(|r| r.read),
                    io.map(|r| r.write),
                ],
                ..Row::default()
            }
        });
        let (mut closed, mut nobody) = (Rate::default(), Rate::default());
        for (cause, r) in f.disks.iter().flat_map(|d| &d.causes) {
            let sum = match cause {
                Cause::App(_) => continue,
                Cause::Closed => &mut closed,
                Cause::Together(_) | Cause::Unassigned => &mut nobody,
            };
            sum.read += r.read;
            sum.write += r.write;
        }
        let rows: Vec<Row> = rows.collect();
        let sum = |i: usize| rows.iter().filter_map(|r| r.values[i]).sum::<f64>();
        let gpu: f64 = f.gpus.iter().filter_map(|g| g.percent).map(f64::from).sum();
        let vram: f64 = f.gpus.iter().filter_map(|g| g.vram_used).sum::<u64>() as f64;
        let disks = f
            .disks
            .iter()
            .filter_map(|d| d.rate)
            .fold(Rate::default(), |a, b| Rate { read: a.read + b.read, write: a.write + b.write });

        let mut rest = Row::line("apps", t.other);
        rest.values[USED] = Some((mem.apps as f64 - sum(USED)).max(0.0));
        rest.values[CPU] = Some(100.0 * f.cpu.by_closed / x.threads());
        rest.values[READ] = Some(closed.read);
        rest.values[WRITE] = Some(closed.write);
        let mut zram = Row::line("zram", t.zram);
        zram.values[USED] = Some(mem.zram as f64);
        let mut kernel = Row::line("kernel", t.kernel);
        kernel.values[USED] = Some((mem.kernel + mem.huge) as f64);
        kernel.values[CPU] = Some(100.0 * f.cpu.by_kernel / x.threads());
        let mut open = Row::line("unassigned", t.unassigned);
        open.values[USED] = Some(mem.unassigned as f64);
        open.values[CACHED] = Some((mem.cached as f64 - sum(CACHED)).max(0.0));
        open.values[SWAP] = Some((mem.swap_used as f64 - sum(SWAP)).max(0.0));
        open.values[GPU] = Some((gpu - sum(GPU)).max(0.0));
        open.values[VRAM] = Some((vram - sum(VRAM)).max(0.0));
        open.values[READ] = Some(nobody.read);
        open.values[WRITE] = Some(nobody.write);
        let mut total = Row::line("Total", t.text);
        total.values = [
            Some(mem.used as f64),
            Some(mem.cached as f64),
            Some(mem.swap_used as f64),
            Some(100.0 * f.cpu.busy / x.threads()),
            Some(gpu),
            Some(vram),
            Some(disks.read),
            Some(disks.write),
        ];
        self.table(c, x, area, frozen, "Apps", rows, rest, vec![zram, kernel, open], total);
    }

    /// Single processes, of one app or of all.
    fn processes(&mut self, c: &mut Canvas, x: &Context, area: (i32, i32, i32, i32), frozen: bool, app: Option<&App>) {
        let t = x.t;
        let wanted = app.map_or(Wanted::All, |a| Wanted::App(a.key.clone()));
        let list = x.v.processes.as_ref().filter(|(w, _)| *w == wanted).map(|(_, l)| l);
        let Some(list) = list else {
            c.card(t, area.0, area.1, area.2, area.3, "Processes", "", &t.main);
            let text = if frozen {
                "Single processes were not recorded when the screen was frozen. Space continues."
            } else {
                "reading"
            };
            c.put(area.0 + 3, area.1 + 2, text, t.label, false);
            self.listed.clear();
            return;
        };
        let gpu = |pid: i32, f: fn(&crate::gpu::Gpu, i32) -> f64| x.v.frame.gpus.iter().map(|g| f(g, pid)).sum::<f64>();
        let rows: Vec<Row> = list
            .iter()
            .map(|p| Row {
                key: p.pid.to_string(),
                name: format!("{} {}", p.pid, short_command(&p.command)),
                color: x.color(&p.app),
                strong: x.colors.contains_key(&p.app),
                note: if app.is_none() { p.app_name.clone() } else { String::new() },
                process: true,
                values: [
                    Some(p.used as f64),
                    Some(p.cached as f64),
                    Some(p.swap as f64),
                    p.cpu.map(|v| 100.0 * v / x.threads()),
                    Some(gpu(p.pid, |g, pid| g.percent_of(pid))),
                    Some(gpu(p.pid, |g, pid| g.vram_by_pid.get(&pid).map_or(0.0, |v| *v as f64))),
                    p.io.map(|r| r.read),
                    p.io.map(|r| r.write),
                ],
                ..Row::default()
            })
            .collect();
        let total: [f64; COLUMNS] = match app {
            Some(a) => {
                let io = a.traffic().unwrap_or_default();
                let cpu = 100.0 * a.cpu / x.threads();
                [a.used as f64, a.cached as f64, a.swap.unwrap_or(0) as f64, cpu, a.gpu, a.vram as f64, io.read, io.write]
            }
            None => {
                let m = x.v.frame.mem.unwrap_or_default();
                let gpus = &x.v.frame.gpus;
                let io = x.v.frame.disks.iter().filter_map(|d| d.rate);
                let (read, write) = io.fold((0.0, 0.0), |(r, w), d| (r + d.read, w + d.write));
                let percent = gpus.iter().filter_map(|g| g.percent).map(f64::from).sum();
                let vram = gpus.iter().filter_map(|g| g.vram_used).sum::<u64>() as f64;
                let cpu = 100.0 * x.v.frame.cpu.busy / x.threads();
                [m.used as f64, m.cached as f64, m.swap_used as f64, cpu, percent, vram, read, write]
            }
        };
        // What the processes do not have alone: shared memory, the kernel's part, ended ones.
        let mut shared = Row::line("shared, kernel, ended", t.kernel);
        let mut rest = Row::line("processes", t.other);
        for i in [CACHED, READ, WRITE] {
            // Sums of estimates would only look exact.
            shared.values[i] = None;
            rest.values[i] = None;
        }
        for i in [USED, SWAP, CPU, GPU, VRAM] {
            let sum: f64 = rows.iter().filter_map(|r| r.values[i]).sum();
            let known = i != CPU || rows.iter().any(|r| r.values[CPU].is_some());
            shared.values[i] = known.then_some((total[i] - sum).max(0.0));
        }
        let mut sum = Row::line("Total", t.text);
        sum.values = total.map(Some);
        let title = if app.is_some() { "Processes" } else { "All processes" };
        let mut fixed = vec![shared];
        if let (None, Some(m)) = (app, x.v.frame.mem) {
            let mut zram = Row::line("zram", t.zram);
            zram.values[USED] = Some(m.zram as f64);
            let mut nobody = Row::line("unassigned", t.unassigned);
            nobody.values[USED] = Some(m.unassigned as f64);
            for i in [GPU, VRAM] {
                nobody.values[i] = fixed[0].values[i].replace(0.0);
            }
            let named = (m.zram + m.unassigned) as f64;
            fixed[0].values[USED] = fixed[0].values[USED].map(|v| (v - named).max(0.0));
            fixed.insert(0, zram);
            fixed.push(nobody);
        }
        self.table(c, x, area, frozen, title, rows, rest, fixed, sum);
    }

    fn details(&mut self, c: &mut Canvas, x: &Context, area: (i32, i32, i32, i32), frozen: bool, key: &str) {
        let (left, y, w, h) = area;
        let t = x.t;
        let Some(app) = x.app(key) else {
            c.card(t, left, y, w, h, "Closed", "", &t.main);
            c.put(left + 3, y + 2, "This app is not running any more. Esc goes back.", t.label, false);
            self.listed.clear();
            return;
        };
        let app = app.clone();
        let high = (h / 3).clamp(4, 11);
        let color = x.color(key);
        let colors = [color.mix(t.panel, 0.45), color, color.mix(t.text, 0.25)];
        let wide = w / 3;
        type Graph = (&'static str, fn(&AppPoint) -> f64, f64, fn(f64) -> String);
        let graphs: [Graph; 3] = [
            ("CPU", |p| p.cpu, 1.0, |v| format!("{v:.1}%")),
            ("RAM used", |p| p.used, 1e7, |v| format!("{:.2} GiB", v / f64::from(1 << 30))),
            ("disks", |p| p.traffic, 1e6, |v| if v < 5e4 { "0 MB/s".into() } else { format!("{} MB/s", rate(v)) }),
        ];
        for (i, (name, value, least, text)) in graphs.into_iter().enumerate() {
            let at = left + i as i32 * wide;
            let wide = if i == 2 { w - 2 * wide } else { wide - 1 };
            let all = x.v.history.app(key, (wide - 4) * 2, value);
            let most = all.iter().copied().fold(0.0, f64::max);
            let title = if i == 0 { format!("{}: {name}", app.name) } else { name.to_string() };
            let now = if i == 2 && app.io.is_none() { None } else { all.last() };
            let right = now.map_or("not counted for system services".to_string(), |now| {
                format!("now {}, highest {}", text(*now), text(most))
            });
            c.card(t, at, y, wide, high, &title, &right, &colors);
            c.graph(at + 2, y + 1, wide - 4, high - 2, &all, most.max(least), &colors, t.track);
        }
        self.processes(c, x, (left, y + high, w, h - high), frozen, Some(&app));
    }
}

/// The program without its folder, then its arguments.
fn short_command(command: &str) -> String {
    let (program, rest) = command.split_once(' ').unwrap_or((command, ""));
    format!("{} {rest}", program.rsplit('/').next().unwrap_or(program)).trim_end().to_string()
}

fn help(c: &mut Canvas, t: &Theme) {
    const TEXT: [(&str, &str); 22] = [
        ("used", "RAM the programs themselves occupy. Only closing them frees it."),
        ("cached", "Files the kernel keeps in RAM for speed. It drops them when RAM is needed."),
        ("swap", "Memory moved out of the way. With zram it is compressed and stays in RAM."),
        ("zram", "The RAM that compressed swap takes. It is part of \"used\"."),
        ("kernel", "RAM and CPU time of the kernel that belong to no app."),
        ("unassigned", "In use, but the kernel does not say by whom. Often drivers."),
        ("", ""),
        ("~", "An estimate. The graphics driver only takes samples per program. Single processes"),
        ("", "can share cached files, and the kernel counts their swapping as disk traffic."),
        ("·", "Nothing, or too little to show."),
        ("—", "Not known. exactop never shows an old value instead."),
        ("CPU %", "Of the whole processor. 100% means every thread is busy."),
        ("busy", "How much of the time a disk was working."),
        ("system services", "The kernel counts their disk traffic only together."),
        ("", ""),
        ("Space", "Freeze the whole screen. Recording goes on in the background."),
        ("↑ ↓ Enter", "Select a line and open the app. Rows stay in place while selected."),
        ("Tab", "All single processes instead of apps."),
        ("/ s", "Search by name, sort by the next column."),
        ("d", "All disks with everyone who causes traffic."),
        ("t", "Next theme. Own ones go to ~/.config/exactop/themes/."),
        ("Esc", "Back."),
    ];
    let (w, h) = (100, TEXT.len() as i32 + 4);
    let (x, y) = ((c.w - w) / 2, (c.h - h) / 2);
    c.card(t, x, y, w, h, "Help", "any key closes this", &t.main);
    for (i, (name, text)) in TEXT.iter().enumerate() {
        c.put(x + 3, y + 2 + i as i32, name, t.main[0], true);
        c.put(x + 21, y + 2 + i as i32, text, t.text, false);
    }
}
