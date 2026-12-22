//! What is on the screen and which key does what.
mod list;
mod panels;
mod table;

use crate::canvas::{Canvas, Click, Spot, app_name, clicked, width};
use crate::collect::{Places, ProcessUse, Update};
use crate::config::{BLOCKS, Config, NETWORK};
use crate::frame::{App, Cause, Frame, Rate};
use crate::history::{AppPoint, History};
use crate::term::Key;
use crate::theme::{Rgb, Theme, ramp};
use list::{CALM, Group, List};
use std::collections::{BTreeSet, HashMap};
use std::time::{Duration, Instant};
use table::{Around, CACHED, CPU, GPU, NAME, READ, Row, SWAP, USED, VRAM, WRITE, ZSWAP};

/// Everything known at one moment. Freezing the screen keeps a copy of it.
#[derive(Clone)]
pub struct View {
    pub frame: Frame,
    pub history: History,
    pub processes: Vec<ProcessUse>,
    pub places: Places,
    pub taken: Instant,
    every: Duration,
}

impl View {
    pub fn new(update: Update, history: History) -> View {
        let Update { frame, places, processes, every } = update;
        View { frame, history, processes, places, taken: Instant::now(), every }
    }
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
    /// The time between two readings was changed.
    Refresh,
    Quit,
}

pub struct Ui {
    config: Config,
    themes: Vec<Theme>,
    theme: usize,
    problem: Option<String>,
    mode: Mode,
    help: bool,
    typing: bool,
    list: List,
    /// What was clicked outside of the list. Only one thing is marked at a time.
    mark: Option<String>,
    last_click: Option<LastClick>,
    spots: Vec<Spot>,
    /// Whether the lower panel has the whole page.
    whole: bool,
    /// Whether an app was opened from the list of all processes.
    from_all: bool,
    colors: HashMap<String, usize>,
    colored: Option<Instant>,
}

/// The titles the panel in the lower half can have.
const LOWER: [&str; 4] = ["Apps", "All processes", "Processes", "Disks and who uses them"];

struct LastClick {
    name: String,
    at: Instant,
    /// The line of the list that was selected before.
    selected: Option<String>,
}

/// Two clicks within this time open an app or enlarge a panel.
const DOUBLE: Duration = Duration::from_millis(400);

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
    /// The app that is marked, or opened.
    marked: Option<&'a String>,
}

/// Columns of the list that would always be empty on this computer.
fn hidden(f: &Frame) -> Vec<usize> {
    let gpu = f.gpus.is_empty().then_some([GPU, VRAM]).into_iter().flatten();
    gpu.chain(f.mem.is_none_or(|m| m.zswap == 0).then_some(ZSWAP)).collect()
}

impl Context<'_> {
    fn hidden(&self) -> Vec<usize> {
        hidden(&self.v.frame)
    }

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
            typing: false,
            list: List::default(),
            mark: None,
            last_click: None,
            spots: Vec::new(),
            whole: false,
            from_all: false,
            colors: HashMap::new(),
            colored: None,
        }
    }

    pub fn theme_names(&self) -> Vec<&str> {
        self.themes.iter().map(|t| t.name.as_str()).collect()
    }

    pub fn every(&self) -> Duration {
        self.config.every()
    }

    fn go(&mut self, mode: Mode) {
        // The same app stays selected, so that it does not have to be found again.
        let selected = match (&self.mode, &mode) {
            (Mode::App(key), Mode::Apps | Mode::Processes) => Some(key.clone()),
            (Mode::Apps | Mode::Processes, Mode::Apps | Mode::Processes) => {
                self.list.selected.as_deref().map(|key| list::app_of(key).to_string())
            }
            _ => None,
        };
        self.from_all = self.mode == Mode::Processes;
        self.mode = mode;
        self.list.reset(selected);
        self.typing = false;
    }

    fn open(&mut self) {
        if let (Mode::Apps | Mode::Processes, Some(key)) = (&self.mode, self.list.current()) {
            self.go(Mode::App(list::app_of(key).to_string()));
        }
    }

    /// What a click at this place would do.
    pub fn at(&self, x: i32, y: i32) -> Option<&Click> {
        clicked(&self.spots, x, y)
    }

    fn click(&mut self, x: i32, y: i32, view: Option<&View>) -> Action {
        let last = self.last_click.take();
        match self.at(x, y).cloned() {
            Some(Click::Press(key)) => return self.key(key, view),
            Some(Click::Sort(column)) => {
                self.list.sort = column;
                self.list.sort_again();
            }
            Some(Click::Scroll(line)) => self.list.scroll_to(line),
            Some(Click::Mark(name)) => {
                // An app is the same thing wherever it is clicked, so its line gets selected.
                let listed = |key: &&str| matches!(self.mode, Mode::Apps | Mode::Processes) && self.list.has(key);
                let elsewhere = name.strip_prefix(&app_name("")).filter(listed).map(table::line_name);
                let outside = elsewhere.is_some();
                let name = elsewhere.unwrap_or(name);
                let line = name.strip_prefix(&table::line_name("")).map(String::from);
                if let Some(last) = last.filter(|l| l.name == name && l.at.elapsed() < DOUBLE) {
                    if let (Some(key), Mode::Apps | Mode::Processes) = (&line, &self.mode) {
                        self.go(Mode::App(list::app_of(key).to_string()));
                        return Action::Nothing;
                    }
                    if name.strip_prefix("panel ").is_some_and(|title| LOWER.contains(&title)) {
                        // The first click was not meant to mark anything.
                        self.mark = None;
                        self.list.select(last.selected);
                        self.enlarge(!self.whole);
                        return Action::Nothing;
                    }
                }
                let selected = self.list.selected.clone();
                self.last_click = Some(LastClick { name: name.clone(), at: Instant::now(), selected });
                let again = self.marked().as_ref() == Some(&name);
                self.unmark();
                match line {
                    _ if again => {}
                    Some(key) => {
                        self.list.select(Some(key));
                        if outside {
                            self.list.keep_in_sight();
                        }
                    }
                    None => self.mark = Some(name),
                }
            }
            None => self.unmark(),
        }
        Action::Nothing
    }

    fn enlarge(&mut self, whole: bool) {
        self.whole = whole;
        self.list.keep_in_sight();
    }

    /// The name of what is marked, in the list or elsewhere.
    fn marked(&self) -> Option<String> {
        self.mark.clone().or(self.list.selected.as_deref().map(table::line_name))
    }

    /// The app whose parts are marked in all blocks.
    fn marked_app(&self) -> Option<String> {
        match (&self.mark, &self.mode) {
            (Some(name), _) => name.strip_prefix(&app_name("")).map(String::from),
            (None, Mode::App(key)) => Some(key.clone()),
            (None, Mode::Apps | Mode::Processes) => self.list.selected.as_deref().map(|key| list::app_of(key).to_string()),
            (None, Mode::Disks) => None,
        }
    }

    fn unmark(&mut self) {
        self.mark = None;
        self.list.select(None);
    }

    pub fn key(&mut self, key: Key, view: Option<&View>) -> Action {
        self.problem = None;
        if key == Key::Quit {
            return Action::Quit;
        }
        if self.typing {
            match key {
                Key::Char(c) => self.list.search(|text| text.push(c)),
                Key::Backspace => self.list.search(|text| _ = text.pop()),
                Key::Enter | Key::Down => self.typing = false,
                Key::Click(x, y) => {
                    if !matches!(self.at(x, y), Some(Click::Press(_))) {
                        self.typing = false;
                    }
                    return self.click(x, y, view);
                }
                Key::Esc => {
                    self.list.search(String::clear);
                    self.typing = false;
                }
                _ => {}
            }
            return Action::Nothing;
        }
        if self.help && key != Key::Char('q') {
            self.help = false;
            return Action::Nothing;
        }
        match key {
            Key::Char('q') => return Action::Quit,
            Key::Char(' ') => return Action::Freeze,
            Key::Char('?') => self.help = true,
            Key::Char('/') if self.mode != Mode::Disks => self.typing = true,
            Key::Char('d') => self.go(if self.mode == Mode::Disks { Mode::Apps } else { Mode::Disks }),
            Key::Tab => self.go(if self.mode == Mode::Processes { Mode::Apps } else { Mode::Processes }),
            Key::Char('s') => {
                let hidden = view.map_or(Vec::new(), |v| hidden(&v.frame));
                self.list.sort = (self.list.sort + 1) % (NAME + 1);
                while hidden.contains(&self.list.sort) {
                    self.list.sort += 1;
                }
                self.list.sort_again();
            }
            Key::Char('f') => self.enlarge(!self.whole),
            Key::Char(number @ '1'..='6') => {
                let block = number as usize - '1' as usize;
                // Over the whole page no block can be seen, so there it only makes sense to show it.
                let show = self.whole || self.config.is_hidden(block);
                if let Err(e) = self.config.show_block(block, show) {
                    self.problem = Some(format!("the choice could not be saved: {e}"));
                }
                self.enlarge(false);
            }
            Key::Char('t') => {
                self.theme = (self.theme + 1) % self.themes.len();
                if let Err(e) = self.config.save_theme(&self.themes[self.theme].name) {
                    self.problem = Some(format!("the theme could not be saved: {e}"));
                }
            }
            Key::Char('r') => {
                if let Err(e) = self.config.next_refresh() {
                    self.problem = Some(format!("the refresh could not be saved: {e}"));
                }
                return Action::Refresh;
            }
            Key::Enter => self.open(),
            Key::Click(x, y) => return self.click(x, y, view),
            Key::Esc if !self.list.filter.is_empty() => self.list.search(String::clear),
            Key::Esc if self.marked().is_some() => self.unmark(),
            Key::Esc if self.whole && self.mode == Mode::Apps => self.enlarge(false),
            Key::Esc => self.go(if self.from_all && self.mode != Mode::Processes { Mode::Processes } else { Mode::Apps }),
            _ if self.mode != Mode::Disks => {
                self.list.key(key);
                if self.list.selected.is_some() {
                    self.mark = None;
                }
            }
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
        let vram = f.gpus.first().and_then(|g| g.vram_total).unwrap_or(0).max(1) as f64;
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
        share_colors(&mut self.colors, &ranked);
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
            self.spots.clear();
            return c;
        };
        if frozen.is_none() || self.colors.is_empty() {
            self.choose_colors(v);
        }
        let colors = self.colors.clone();
        let config = self.config.clone();
        let marked = self.marked_app();
        let x = Context { t: &t, v, config: &config, colors: &colors, marked: marked.as_ref() };
        self.header(&mut c, &x, frozen);

        let (y, missing) = if self.whole { (1, None) } else { top_panels(&mut c, &x) };
        let area = (0, y, w, h - 1 - y);
        match self.mode.clone() {
            Mode::Apps => self.apps(&mut c, &x, area, frozen.is_some(), false),
            Mode::Processes => self.apps(&mut c, &x, area, frozen.is_some(), true),
            Mode::App(key) => self.details(&mut c, &x, area, frozen.is_some(), &key),
            Mode::Disks => panels::disk_details(&mut c, &x, area),
        }
        self.footer(&mut c, &t, frozen.is_some(), missing);
        c.texts_markable();
        for name in self.marked().into_iter().chain(marked.as_deref().map(app_name)).collect::<BTreeSet<_>>() {
            c.mark(&t, &name);
        }
        self.spots = std::mem::take(&mut c.spots);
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
        let late = x.v.taken.elapsed();
        // After a change the next reading may still follow the old time.
        let missing = late > x.v.every.max(self.every()) + Duration::from_secs(3);
        let state = match frozen {
            Some(time) => format!("❚❚ frozen for {} s, still recording", time.as_secs()),
            None if missing => format!("● no new data for {} s", late.as_secs()),
            None => format!("● live   every {} s", self.config.refresh()),
        };
        c.put(12, 0, &state, t.header, frozen.is_some() || missing);
        if let Some(m) = &x.v.frame.mem {
            let left = gib(m.unassigned as f64);
            let text = format!("{:.0}% of used RAM assigned   {left} GiB unassigned", x.v.frame.check.ram_assigned);
            c.right(c.w - 2, 0, &text, t.header, false);
            let half = c.w - 2 - width(&text) + width(text.split("   ").next().unwrap_or(""));
            c.markable("assigned", (c.w - 2 - width(&text), 0, half - (c.w - 2 - width(&text)), 1));
            c.markable("unassigned RAM", (half + 3, 0, c.w - 5 - half, 1));
        }
    }

    /// `missing` is a block that should be shown but does not fit.
    fn footer(&self, c: &mut Canvas, t: &Theme, frozen: bool, missing: Option<usize>) {
        let y = c.h - 1;
        let button = |c: &mut Canvas, x: i32, key: &str, text: &str| {
            if key == NUMBERS {
                // Each number is a button of its own that is lit while its block is shown.
                for i in 0..BLOCKS.len() as i32 {
                    let shown = !self.config.is_hidden(i as usize);
                    let at = x + 2 * i;
                    c.put(at, y, &format!(" {} ", i + 1), if shown { t.on(t.main[1], t.ink) } else { t.label }, shown);
                    if shown {
                        c.shade(at, y, 3, t.main[1]);
                    }
                    c.click((at, y, 3, 1), Click::Press(Key::Char(char::from(b'1' + i as u8))));
                }
                return c.put(x + width(NUMBERS) + 3, y, text, t.label, false);
            }
            let end = c.put(x, y, &format!(" {key} "), t.on(t.main[1], t.ink), true);
            c.shade(x, y, end - x, t.main[1]);
            let last = c.put(end + 1, y, text, t.label, false);
            let press = match key {
                "Space" => Key::Char(' '),
                "Enter" => Key::Enter,
                "Esc" => Key::Esc,
                "Tab" => Key::Tab,
                "← →" => Key::Left,
                _ => key.chars().next().map_or(Key::Esc, Key::Char),
            };
            c.click((x, y, last - x, 1), Click::Press(press));
            if key == "← →" {
                c.click((x + 2, y, 3, 1), Click::Press(Key::Right));
            }
            last
        };
        if self.typing {
            let end = c.put(2, y, " / ", t.on(t.main[1], t.ink), true);
            c.shade(2, y, 3, t.main[1]);
            let end = c.put(end + 1, y, &self.list.filter, t.text, true);
            let end = c.put(end, y, "▏", t.main[0], false);
            let end = button(c, end + 3, "Enter", "keep the search");
            button(c, end + 3, "Esc", "clear it");
            return;
        }
        let theme = if c.w >= 140 { format!("theme: {}", t.name) } else { "theme".into() };
        let refresh = format!("every {} s", self.config.refresh());
        let marked = self.marked().is_some() || !self.list.filter.is_empty();
        let back = match self.mode {
            _ if marked => Some(("Esc", "clear")),
            Mode::App(_) | Mode::Disks | Mode::Processes => Some(("Esc", "back")),
            Mode::Apps => self.whole.then_some(("Esc", "back")),
        };
        let open = matches!(self.mode, Mode::Apps | Mode::Processes).then_some(("Enter", "open app"));
        let keys = [
            Some(("Space", if frozen { "continue" } else { "freeze" })),
            open,
            back,
            Some(("Tab", if self.mode == Mode::Processes { "apps" } else { "processes" })),
            open.is_some().then_some(("← →", "fold")),
            (self.mode != Mode::Disks).then_some(("/", "search")),
            (self.mode != Mode::Disks).then_some(("s", "sort")),
            Some(("d", if self.mode == Mode::Disks { "apps" } else { "disks" })),
            Some(("f", if self.whole { "show panels" } else { "whole page" })),
            Some((NUMBERS, "blocks")),
            Some(("r", refresh.as_str())),
            Some(("t", theme.as_str())),
            Some(("?", "help")),
            Some(("q", "quit")),
        ];
        let mut keys: Vec<(&str, &str)> = keys.into_iter().flatten().collect();
        let long = |keys: &[(&str, &str)], gap: i32| keys.iter().map(|(k, t)| width(k) + width(t) + 3 + gap).sum::<i32>();
        // The help lists all of them, so the less common ones may go.
        let problem = self.problem.clone().or(missing.map(|i| format!("no room for {} {}", i + 1, BLOCKS[i])));
        let room = c.w - 2 - problem.as_ref().map_or(0, |p| width(p).min(50) + 1);
        for less in ["r", "← →", NUMBERS, "f", "s", "d", "/"] {
            if long(&keys, 1) > room {
                keys.retain(|(key, _)| *key != less);
            }
        }
        let gap = (1..=3).rev().find(|gap| long(&keys, *gap) <= room).unwrap_or(1);
        let mut x = 2;
        for (key, text) in keys {
            x = button(c, x, key, text) + gap;
        }
        if let Some(problem) = &problem {
            c.clip(x, y, problem, c.w - x - 1, t.heat[4], true);
        }
    }

    /// All apps with the programs they started, or with every single process.
    fn apps(&mut self, c: &mut Canvas, x: &Context, area: (i32, i32, i32, i32), frozen: bool, all: bool) {
        let f = &x.v.frame;
        let t = x.t;
        let mem = f.mem.unwrap_or_default();
        let mut processes: HashMap<&str, Vec<&ProcessUse>> = HashMap::new();
        for p in &x.v.processes {
            processes.entry(&p.app).or_default().push(p);
        }
        let groups: Vec<Group> = f
            .apps
            .iter()
            .map(|a| {
                let io = a.traffic();
                let row = Row {
                    key: a.key.clone(),
                    name: a.name.clone(),
                    pid: if a.pids.len() > 1 { format!("×{}", a.pids.len()) } else { String::new() },
                    color: x.color(&a.key),
                    strong: x.colors.contains_key(&a.key),
                    spark: Some(x.v.history.app(&a.key, (area.2 / 2).max(64), |p| p.cpu)),
                    values: [
                        Some(a.used as f64),
                        Some(a.cached as f64),
                        a.swap.map(|s| s as f64),
                        Some(a.zswap as f64),
                        Some(100.0 * a.cpu / x.threads()),
                        (a.gpu > 0.0 || !a.gpu_partly).then_some(a.gpu),
                        (a.vram > 0 || !a.gpu_partly).then_some(a.vram as f64),
                        io.map(|r| r.read),
                        io.map(|r| r.write),
                    ],
                    partly: a.gpu_partly.then_some(VRAM),
                    ..Row::default()
                };
                let list = processes.get(a.key.as_str()).map_or(&[][..], Vec::as_slice);
                let children = self.programs(x, &row, list, all);
                Group { row, children }
            })
            .collect();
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
        let sum = |i: usize| groups.iter().filter_map(|g| g.row.values[i]).sum::<f64>();
        let gpu: f64 = f.gpus.first().and_then(|g| g.percent).map_or(0.0, f64::from);
        let vram: f64 = f.gpus.first().and_then(|g| g.vram_used).unwrap_or(0) as f64;
        let disks = f
            .disks
            .iter()
            .filter_map(|d| d.rate)
            .fold(Rate::default(), |a, b| Rate { read: a.read + b.read, write: a.write + b.write });

        let mut rest = Row::line("apps", t.other);
        let mut gone = Row::line("closed apps", t.other);
        gone.values[USED] = Some((mem.apps as f64 - sum(USED)).max(0.0));
        gone.values[CACHED] = Some((mem.cached_by_apps as f64 - sum(CACHED)).max(0.0));
        gone.values[SWAP] = Some(f.closed_swap as f64);
        gone.values[ZSWAP] = Some(f.closed_zswap as f64);
        gone.values[CPU] = Some(100.0 * f.cpu.by_closed / x.threads());
        gone.values[READ] = Some(closed.read);
        gone.values[WRITE] = Some(closed.write);
        let compressed = [("zram", mem.zram), ("zswap", mem.zswap)].into_iter().filter(|(_, ram)| *ram > 0).map(|(name, ram)| {
            let mut row = Row::line(name, t.zram);
            row.values[USED] = Some(ram as f64);
            row
        });
        let mut kernel = Row::line("kernel", t.kernel);
        kernel.values[USED] = Some((mem.kernel + mem.huge) as f64);
        kernel.values[CPU] = Some(100.0 * f.cpu.by_kernel / x.threads());
        let mut driver = Row::line("graphics driver", t.graphics);
        driver.values[USED] = Some(mem.graphics as f64);
        driver.partly = mem.graphics_guessed.then_some(USED);
        let mut open = Row::line("unassigned", t.unassigned);
        open.values[USED] = Some(mem.unassigned as f64);
        open.values[CACHED] = Some((mem.cached - mem.cached_by_apps) as f64);
        open.values[SWAP] = Some((mem.swap_used as f64 - sum(SWAP) - f.closed_swap as f64).max(0.0));
        open.values[ZSWAP] = Some((mem.zswap as f64 - sum(ZSWAP) - f.closed_zswap as f64).max(0.0));
        open.values[GPU] = Some((gpu - sum(GPU)).max(0.0));
        open.values[VRAM] = Some((vram - sum(VRAM)).max(0.0));
        open.values[READ] = Some(nobody.read);
        open.values[WRITE] = Some(nobody.write);
        let mut total = Row::line("Total", t.text);
        total.values = [
            Some(mem.used as f64),
            Some(mem.cached as f64),
            Some(mem.swap_used as f64),
            Some(mem.zswap as f64),
            Some(100.0 * f.cpu.busy / x.threads()),
            Some(gpu),
            Some(vram),
            Some(disks.read),
            Some(disks.write),
        ];
        let title = if all { "All processes" } else { "Apps" };
        let has_driver = mem.graphics > 0 || !f.gpus.is_empty();
        let fixed = if area.3 >= 16 {
            let driver = has_driver.then_some(driver);
            [gone].into_iter().chain(compressed).chain([kernel]).chain(driver).chain([open]).collect()
        } else {
            // In a small window every line counts.
            rest.values = gone.values;
            if has_driver {
                kernel.name = "kernel, graphics driver".into();
                kernel.values[USED] = kernel.values[USED].zip(driver.values[USED]).map(|(a, b)| a + b);
                kernel.partly = driver.partly;
            }
            compressed.chain([kernel, open]).collect()
        };
        let around = Around { title, wide: all, rest, fixed, total };
        self.list.draw(c, x, area, frozen, groups, around);
    }

    /// The lines below an app: every process, or only the large programs it started.
    fn programs(&self, x: &Context, app: &Row, list: &[&ProcessUse], all: bool) -> Vec<Row> {
        // Many browsers and others consist of the same program many times. That is no news.
        let main = app.name.split(" · ").next().unwrap_or("");
        let first = list.iter().min_by_key(|p| p.start).map_or("", |p| p.program.as_str());
        let folded = self.list.is_folded(&app.key);
        let mut programs: Vec<Vec<&ProcessUse>> = Vec::new();
        for p in list {
            match programs.iter_mut().find(|same| folded && same[0].program == p.program) {
                Some(same) => same.push(p),
                None => programs.push(vec![p]),
            }
        }
        let rows = programs.into_iter().map(|same| {
            let program = &same[0].program;
            let mut row = process(x, same[0], app.values[CACHED]);
            if same.len() > 1 {
                for p in &same[1..] {
                    for (sum, value) in row.values.iter_mut().zip(process(x, p, None).values) {
                        *sum = sum.zip(value).map(|(a, b)| a + b).or(*sum).or(value);
                    }
                }
                // Shared memory counts in every process, but it cannot be more than the app has.
                for (sum, most) in row.values.iter_mut().zip(app.values) {
                    *sum = sum.map(|s| s.min(most.unwrap_or(s)));
                }
                // Cached files are shared so often that their sum would mean nothing.
                row.values[CACHED] = None;
                row.name = format!("{program} ×{}", same.len());
                row.pid.clear();
                row.key.clone_from(program);
            } else if !all {
                row.name.clone_from(program);
            }
            row.key = format!("{}\n{}", app.key, row.key);
            row.child = true;
            row.color = x.t.soft(app.color, 0.3);
            // What is shown already may shrink a little before it goes.
            let least = if self.list.has(&row.key) { 0.5 } else { 1.0 };
            let large = LARGE.iter().any(|(column, value)| row.values[*column].unwrap_or(0.0) >= value * least);
            row.minor = !(all || large && !program.eq_ignore_ascii_case(main) && program != first);
            row
        });
        rows.collect()
    }

    /// The single processes of one app.
    fn processes(&mut self, c: &mut Canvas, x: &Context, area: (i32, i32, i32, i32), frozen: bool, app: &App) {
        let t = x.t;
        let rows = x.v.processes.iter().filter(|p| p.app == app.key).map(|p| process(x, p, Some(app.cached as f64)));
        let groups: Vec<Group> = rows.map(|row| Group { row, children: Vec::new() }).collect();
        let io = app.traffic().unwrap_or_default();
        let cpu = 100.0 * app.cpu / x.threads();
        let swap = app.swap.unwrap_or(0) as f64;
        let total =
            [app.used as f64, app.cached as f64, swap, app.zswap as f64, cpu, app.gpu, app.vram as f64, io.read, io.write];
        // What the processes do not have alone: shared memory, the kernel's part, ended ones.
        let mut shared = Row::line("shared, kernel, ended", t.kernel);
        let mut rest = Row::line("processes", t.other);
        for i in [CACHED, ZSWAP, READ, WRITE] {
            // Sums of estimates would only look exact.
            shared.values[i] = None;
            rest.values[i] = None;
        }
        for i in [USED, SWAP, CPU, GPU, VRAM] {
            let sum: f64 = groups.iter().filter_map(|g| g.row.values[i]).sum();
            let known = i != CPU || groups.iter().any(|g| g.row.values[CPU].is_some());
            shared.values[i] = known.then_some((total[i] - sum).max(0.0));
        }
        let mut sum = Row::line("Total", t.text);
        sum.values = total.map(Some);
        let around = Around { title: "Processes", wide: true, rest, fixed: vec![shared], total: sum };
        self.list.draw(c, x, area, frozen, groups, around);
    }

    fn details(&mut self, c: &mut Canvas, x: &Context, area: (i32, i32, i32, i32), frozen: bool, key: &str) {
        let (left, y, w, h) = area;
        let t = x.t;
        let Some(app) = x.app(key) else {
            c.card(t, left, y, w, h, "Closed", "", &t.main);
            c.put(left + 3, y + 2, "This app is not running any more. Esc goes back.", t.label, false);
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
        self.processes(c, x, (left, y + high, w, h - high), frozen, &app);
    }
}

/// `ranked` has the most noticeable app first.
fn share_colors(colors: &mut HashMap<String, usize>, ranked: &[(f64, &str)]) {
    colors.retain(|key, _| ranked.iter().take(11).any(|(_, k)| k == key));
    let score = |key: &String| ranked.iter().find(|(_, k)| k == key).map_or(0.0, |r| r.0);
    for (value, key) in ranked.iter().take(7) {
        if colors.contains_key(*key) {
            continue;
        }
        let free = (0..7).find(|slot| !colors.values().any(|s| s == slot));
        // With all of them taken the least noticeable app has to give its color away, but not
        // to one that is hardly more noticeable, or the two would change places all the time.
        let slot = free.or_else(|| {
            let last = colors.keys().min_by(|a, b| score(a).total_cmp(&score(b)))?.clone();
            if score(&last) * 1.3 < *value { colors.remove(&last) } else { None }
        });
        if let Some(slot) = slot {
            colors.insert((*key).to_string(), slot);
        }
    }
}

/// The button with the numbers of all blocks.
const NUMBERS: &str = "1 2 3 4 5 6";

/// A block, the least width it needs and how much of the rest it gets.
type Share = (usize, i32, i32);

/// How wide every block of a row gets. Those at the end go first if there is not enough room.
fn divide(row: &mut Vec<Share>, w: i32) -> Vec<i32> {
    while row.iter().map(|b| b.1 + 1).sum::<i32>() - 1 > w && row.len() > 1 {
        row.pop();
    }
    let mut room = w - row.len() as i32 + 1;
    let mut fixed = None;
    if let Some(at) = row.iter().position(|b| b.0 == TEMPERATURES).filter(|_| row.len() > 1) {
        // With bars it needs 55 characters. What lies between would only be empty.
        let (_, least, part) = row[at];
        let extra = room - row.iter().map(|b| b.1).sum::<i32>();
        let share = least + extra * part / row.iter().map(|b| b.2).sum::<i32>();
        let wide = if share >= 46 { share.max(55) } else { least };
        room -= wide;
        fixed = Some((at, wide));
    }
    let open = |i: &usize| fixed.is_none_or(|(at, _)| at != *i);
    let sum = |f: fn(&Share) -> i32| (0..row.len()).filter(open).map(|i| f(&row[i])).sum::<i32>();
    let (least, parts) = (sum(|b| b.1), sum(|b| b.2).max(1));
    let mut wide: Vec<i32> = (0..row.len())
        .map(|i| match fixed {
            Some((at, wide)) if at == i => wide,
            _ => row[i].1 + (room - least) * row[i].2 / parts,
        })
        .collect();
    // What rounding leaves over goes to the last one.
    if let Some(last) = (0..row.len()).rfind(open) {
        wide[last] += w - row.len() as i32 + 1 - wide.iter().sum::<i32>();
    }
    wide
}

const TEMPERATURES: usize = 3;

/// The blocks that are not hidden. Returns the line below and a block without enough room.
fn top_panels(c: &mut Canvas, x: &Context) -> (i32, Option<usize>) {
    type Draw = fn(&mut Canvas, &Context, i32, i32, i32, i32);
    const DRAW: [Draw; 6] = [panels::memory, panels::cpu, panels::gpu, panels::sensors, panels::disks, panels::network];
    const ROWS: [&[Share]; 2] =
        [&[(0, 55, 1), (1, 54, 1)], &[(2, 32, 36), (TEMPERATURES, 30, 27), (4, 43, 55), (NETWORK, 26, 11)]];
    let (w, h) = (c.w, c.h);
    let (first, second) = if h >= 50 { (14, 12) } else { (11, 9) };
    let (mut y, mut missing) = (1, None);
    for (row, high) in ROWS.into_iter().zip([first, second]) {
        let there = |b: &&Share| !x.config.is_hidden(b.0) && (b.0 != 2 || !x.v.frame.gpus.is_empty());
        let mut row: Vec<Share> = row.iter().filter(there).copied().collect();
        if row.is_empty() {
            continue;
        }
        let last = row[row.len() - 1].0;
        let wide = divide(&mut row, w);
        missing = missing.or(row.iter().all(|b| b.0 != last).then_some(last));
        let mut left = 0;
        for ((block, ..), wide) in row.iter().zip(wide) {
            DRAW[*block](c, x, left, y, wide, high);
            left += wide + 1;
        }
        y += high;
    }
    (y, missing)
}

/// From where on a program gets a line of its own below its app: bytes, percent, bytes per second.
const LARGE: [(usize, f64); 6] = [(USED, 2.5e8), (CPU, 1.0), (GPU, 5.0), (VRAM, 2.5e8), (READ, 5e6), (WRITE, 5e6)];

/// `cached` is what its app has. A process often uses files that count for another app, but
/// its part of this one cannot be larger than the whole.
fn process(x: &Context, p: &ProcessUse, cached: Option<f64>) -> Row {
    let gpu = |f: fn(&crate::gpu::Gpu, i32) -> f64| match x.v.frame.gpus.first() {
        Some(g) if g.hidden.contains(&p.pid) => None,
        g => Some(g.map_or(0.0, |g| f(g, p.pid))),
    };
    Row {
        key: p.pid.to_string(),
        name: format!("{} {}", p.program, p.arguments).trim_end().to_string(),
        pid: p.pid.to_string(),
        color: x.color(&p.app),
        process: true,
        values: [
            Some(p.used as f64),
            Some((p.cached as f64).min(cached.unwrap_or(f64::MAX))),
            Some(p.swap as f64),
            // The kernel only counts it for the whole app.
            None,
            p.cpu.map(|v| 100.0 * v / x.threads()),
            gpu(|g, pid| g.percent_of(pid)),
            gpu(|g, pid| g.vram_by_pid.get(&pid).map_or(0.0, |v| *v as f64)),
            p.io.map(|r| r.read),
            p.io.map(|r| r.write),
        ],
        ..Row::default()
    }
}

fn help(c: &mut Canvas, t: &Theme) {
    const TEXT: [(&str, &str); 31] = [
        ("used", "RAM the programs themselves occupy. Only closing them frees it."),
        ("cached", "Files the kernel keeps in RAM for speed. It drops them when RAM is needed."),
        ("swap", "Memory moved out of the way. In zram and zswap it is compressed and stays in RAM."),
        ("zram, zswap", "The RAM that compressed swap takes. It is part of \"used\". Per app only for zswap."),
        ("closed apps", "What programs left behind that have ended. Mostly files kept in RAM."),
        ("kernel", "RAM and CPU time of the kernel that belong to no app."),
        ("graphics driver", "RAM it takes for the programs that use the graphics card."),
        ("unassigned", "In use, but the kernel does not say by whom. Often drivers."),
        ("~", "An estimate. The graphics driver only takes samples per program. Processes can"),
        ("", "share cached files, and the kernel counts their swapping as disk traffic."),
        ("·", "Nothing, or too little to show."),
        ("—", "Not known. exactop never shows an old value instead."),
        ("CPU %", "Of the whole processor. 100% means every thread is busy."),
        ("×8", "The number of processes."),
        ("busy", "How much of the time a disk was working. Small saves and TRIM take time, but"),
        ("", "move hardly any data. TRIM tells an SSD which blocks are free again."),
        ("system services", "The kernel counts their disk traffic only together."),
        ("", ""),
        ("Space", "Freeze the whole screen. Recording goes on in the background."),
        ("mouse", "Click anything to mark or unmark it. An app gets marked in every block."),
        ("↑ ↓ Enter", "Select a line, which keeps the order, and open its app. Or click it twice."),
        ("f", "The lower panel over the whole page. Or click its title twice."),
        ("1 to 6", "Hide or show a block. Or click its number in the title or at the bottom."),
        ("Page ↑ ↓, wheel", "Scroll. Hold Shift to select text with the mouse."),
        ("← →", "One line for equal programs, or one each. For the selected app or for all."),
        ("Tab", "Every single process below its app, instead of only the large programs."),
        ("/ s", "Search by name or process ID, sort by the next column. Or click its title."),
        ("d", "All disks with everyone who causes traffic."),
        ("r", "How often everything is read: every 0.5, 1, 2, 5 or 10 s."),
        ("t", "Next theme. Own ones go to ~/.config/exactop/themes/."),
        ("Esc", "Unmark, or go back."),
    ];
    let lines = TEXT.len() as i32;
    // An empty line above and below, if there is room for it.
    let edge = if c.h >= lines + 4 { 2 } else { 1 };
    let (w, h) = (104, lines + 2 * edge);
    let (x, y) = ((c.w - w) / 2, (c.h - h) / 2);
    c.card(t, x, y, w, h, "Help", "any key closes this", &t.main);
    let mut striped = false;
    for (line, (name, text)) in (y + edge..).zip(TEXT) {
        // A second line belongs to the name above it.
        striped = if text.is_empty() { false } else { striped != !name.is_empty() };
        if striped {
            // Stronger than in the list, because there are no bars that lead the eye.
            c.fill(x + 1, line, w - 2, 1, t.row.mix(t.track, 0.4));
        }
        c.put(x + 3, line, name, t.main[0], true);
        c.put(x + 21, line, text, t.text, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_always_fill_the_width() {
        let all = [(2, 32, 36), (TEMPERATURES, 30, 27), (4, 43, 55), (NETWORK, 26, 11)];
        for w in SMALLEST.0..400 {
            for choice in 1..16 {
                let mut row: Vec<Share> = (0..4).filter(|i| choice & (1 << i) != 0).map(|i| all[i]).collect();
                let count = row.len();
                let wide = divide(&mut row, w);
                assert_eq!(wide.iter().sum::<i32>() + wide.len() as i32 - 1, w, "{row:?}");
                assert!(wide.iter().zip(&row).all(|(wide, block)| *wide >= block.1), "{row:?} at {w}: {wide:?}");
                assert!(row.len() == count || w < 134, "{count} blocks have to fit into {w}");
            }
        }
    }

    #[test]
    fn a_large_new_app_always_gets_a_color() {
        let mut colors = HashMap::new();
        let old = [(0.09, "a"), (0.08, "b"), (0.07, "c"), (0.06, "d"), (0.05, "e"), (0.04, "f"), (0.03, "g"), (0.02, "h")];
        share_colors(&mut colors, &old);
        assert_eq!(colors.len(), 7);
        let before = colors.clone();
        // Two that are about equal do not take the color from each other.
        let mut close = old;
        (close[6], close[7]) = ((0.031, "h"), (0.03, "g"));
        share_colors(&mut colors, &close);
        assert_eq!(colors, before);
        // A game with many GiB starts while all seven colors are taken.
        let mut new = vec![(0.6, "game")];
        new.extend(old);
        share_colors(&mut colors, &new);
        assert!(colors.contains_key("game"), "the largest app is hidden in \"other apps\"");
        // It has the color of the smallest one, all others keep theirs.
        assert_eq!(colors.len(), 7);
        assert!(!colors.contains_key("g"));
        assert!("abcdef".chars().all(|k| colors.get(&k.to_string()) == before.get(&k.to_string())));
    }
}
