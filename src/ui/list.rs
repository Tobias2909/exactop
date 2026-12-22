//! The list below the panels: which lines it has, in which order, and which are on the screen.
use super::Context;
use super::table::{self, Around, NAME, Row};
use crate::canvas::Canvas;
use crate::term::Key;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

/// Lines only appear, leave and change places this often, so that the list can be read.
/// Their numbers are always current.
pub const CALM: Duration = Duration::from_secs(5);

/// An app with its programs, or a process alone.
pub struct Group {
    pub row: Row,
    pub children: Vec<Row>,
}

#[derive(Default)]
pub struct List {
    /// The column the list is sorted by.
    pub sort: usize,
    pub filter: String,
    pub selected: Option<String>,
    /// Whether the selected line has to stay on the screen.
    follow: bool,
    scroll: usize,
    /// The lines as they were arranged last, looking like something that has ended since.
    order: Vec<Row>,
    arranged: Option<Instant>,
    page: usize,
    /// The first line on the screen.
    first: Option<String>,
    /// Whether equal programs share a line, and the apps where it is the other way round.
    folded: bool,
    turned: HashSet<String>,
}

/// Lines below an app have its key in front of their own.
pub fn app_of(key: &str) -> &str {
    key.split('\n').next().unwrap_or(key)
}

impl List {
    /// Starts over for another list, with `selected` at the top of the screen.
    pub fn reset(&mut self, selected: Option<String>) {
        self.scroll = if selected.is_some() { 1 << 30 } else { 0 };
        self.follow = selected.is_some();
        self.selected = selected;
        self.filter.clear();
        self.sort_again();
    }

    pub fn sort_again(&mut self) {
        self.order.clear();
        self.arranged = None;
    }

    pub fn search(&mut self, change: impl FnOnce(&mut String)) {
        change(&mut self.filter);
        self.scroll = 0;
        self.sort_again();
    }

    pub fn has(&self, key: &str) -> bool {
        self.order.iter().any(|r| r.key == key)
    }

    /// The selected line, or the first one.
    pub fn current(&self) -> Option<&str> {
        self.selected.as_deref().or(self.order.first().map(|r| r.key.as_str()))
    }

    /// Selects a line that is on the screen, or nothing.
    pub fn select(&mut self, key: Option<String>) {
        self.selected = key;
        self.follow = false;
    }

    /// After the size of the list has changed the selected line has to be found again.
    pub fn keep_in_sight(&mut self) {
        self.follow = self.selected.is_some();
    }

    pub fn scroll_to(&mut self, line: usize) {
        self.scroll = line;
        self.follow = false;
    }

    pub fn is_folded(&self, app: &str) -> bool {
        self.folded != self.turned.contains(app)
    }

    /// Folds the selected app, or all of them.
    fn fold(&mut self, folded: bool) {
        if let Some(app) = self.selected.as_deref().map(app_of).map(String::from) {
            if self.folded == folded {
                self.turned.remove(&app);
            } else {
                self.turned.insert(app.clone());
            }
            if folded {
                self.selected = Some(app);
            }
        } else {
            self.folded = folded;
            self.turned.clear();
        }
        self.arranged = None;
    }

    /// Moves the selection, or the whole list while nothing is selected.
    fn step(&mut self, step: i64) {
        let position = |key: &String| self.order.iter().position(|r| r.key == *key);
        let to = |at: usize| (at as i64).saturating_add(step).max(0) as usize;
        match self.selected.as_ref().and_then(position) {
            Some(at) => {
                self.selected = self.order.get(to(at).min(self.order.len() - 1)).map(|r| r.key.clone());
                self.follow = true;
            }
            None => self.scroll = to(self.scroll),
        }
    }

    pub fn key(&mut self, key: Key) {
        let page = self.page as i64;
        match key {
            Key::Up | Key::Down if self.selected.is_none() => {
                self.selected = self.first.clone();
                self.follow = true;
            }
            Key::Up => self.step(-1),
            Key::Down => self.step(1),
            Key::PageUp => self.step(-page),
            Key::PageDown => self.step(page),
            Key::Home => self.step(-1_000_000),
            Key::End => self.step(1_000_000),
            Key::WheelUp | Key::WheelDown => {
                self.follow = false;
                self.scroll = if key == Key::WheelUp { self.scroll.saturating_sub(3) } else { self.scroll + 3 };
            }
            Key::Left => self.fold(true),
            Key::Right => self.fold(false),
            _ => {}
        }
    }

    /// Decides which lines there are. While something is selected the old ones keep their order.
    fn arrange(&mut self, groups: &mut [Group]) {
        let filter = self.filter.to_lowercase();
        let matches = |r: &Row| r.name.to_lowercase().contains(&filter) || r.pid.contains(&filter);
        let places: HashMap<String, usize> = match self.selected {
            Some(_) => self.order.drain(..).enumerate().map(|(i, r)| (r.key, i)).collect(),
            None => HashMap::new(),
        };
        let place = |r: &Row| places.get(&r.key).copied().unwrap_or(usize::MAX);
        let by = |a: &Row, b: &Row| match self.sort {
            NAME => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            column => b.values[column].unwrap_or(-1.0).total_cmp(&a.values[column].unwrap_or(-1.0)),
        };
        let compare = |a: &Row, b: &Row| place(a).cmp(&place(b)).then_with(|| by(a, b)).then_with(|| a.key.cmp(&b.key));
        groups.sort_by(|a, b| compare(&a.row, &b.row));
        let mut order = Vec::new();
        for group in groups {
            group.children.sort_by(compare);
            // The name of an app finds all of it, the name of a program only that program.
            let whole = matches(&group.row);
            let found: Vec<&Row> = group.children.iter().filter(|r| if whole { !r.minor } else { matches(r) }).collect();
            if whole || !found.is_empty() {
                order.extend([&group.row].into_iter().chain(found).map(Row::ended));
            }
        }
        self.order = order;
        self.arranged = Some(Instant::now());
        // What was selected may be gone, then its app is the next best.
        if let Some(key) = self.selected.take() {
            self.selected = [key.as_str(), app_of(&key)].into_iter().find(|k| self.has(k)).map(String::from);
        }
    }

    /// Draws the lines that fit and puts all other apps into one, so that the sum stays right.
    pub fn draw(
        &mut self,
        c: &mut Canvas,
        x: &Context,
        area: (i32, i32, i32, i32),
        frozen: bool,
        mut groups: Vec<Group>,
        mut around: Around,
    ) {
        if self.arranged.is_none_or(|at| at.elapsed() >= CALM && !frozen) {
            self.arrange(&mut groups);
        }
        let top = table::highest(groups.iter().map(|g| &g.row));
        let now: HashMap<&str, &Row> =
            groups.iter().flat_map(|g| [&g.row].into_iter().chain(&g.children)).map(|r| (r.key.as_str(), r)).collect();
        let lines: Vec<&Row> = self.order.iter().map(|old| now.get(old.key.as_str()).copied().unwrap_or(old)).collect();

        // Two borders, the titles, the line for the rest and the total.
        let room = (area.3 - 5 - around.fixed.len() as i32).max(1) as usize;
        // One line less, because the name of the app can cover the first one.
        self.page = (room - 1).max(1);
        let selected = self.selected.as_ref().and_then(|s| lines.iter().position(|r| r.key == *s));
        if let (Some(at), true) = (selected, self.follow) {
            // The first line on the screen always names the app, see below.
            let last = at - usize::from(lines[at].child);
            self.scroll = self.scroll.clamp((at + 1).saturating_sub(room).min(last), last);
        }
        let end = lines.len().saturating_sub(room);
        self.scroll = self.scroll.min(end);
        let mut shown: Vec<Row> = lines.iter().skip(self.scroll).take(room).map(|r| (*r).clone()).collect();
        for (i, row) in shown.iter_mut().enumerate() {
            row.last = lines.get(self.scroll + i + 1).is_none_or(|next| !next.child);
            if row.pid == "ended" {
                row.color = x.t.dim;
            }
        }
        // Programs without their app would be a riddle.
        if let Some(first) = shown.first_mut().filter(|r| r.child)
            && let Some(app) = lines.iter().find(|r| r.key == app_of(&first.key))
        {
            *first = (*app).clone();
        }

        let position: HashMap<&str, usize> = lines.iter().enumerate().map(|(i, r)| (r.key.as_str(), i)).collect();
        let (mut above, mut below) = (0, 0);
        for group in groups.iter().filter(|g| !shown.iter().any(|r| r.key == g.row.key)) {
            match position.get(group.row.key.as_str()) {
                Some(at) if *at < self.scroll => above += 1,
                _ => below += 1,
            }
            for (sum, value) in around.rest.values.iter_mut().zip(group.row.values) {
                *sum = sum.map(|s| s + value.unwrap_or(0.0));
            }
        }
        // Says where the apps are that this line stands for.
        let what = &around.rest.name;
        around.rest.name = match (above, below) {
            (0, 0) if around.rest.values.iter().flatten().any(|v| *v > 0.0) => "closed apps".into(),
            (0, 0) => String::new(),
            // Most of them cannot be scrolled to, because their names do not match.
            _ if !self.filter.is_empty() => format!("{} other {what}", above + below),
            (0, _) => format!("↓ {below} more {what}"),
            (_, 0) => format!("↑ {above} more {what}"),
            _ => format!("↑ {above} ↓ {below} more {what}"),
        };
        let one_way = (self.scroll > 0) != (self.scroll < end);
        around.rest.pid = if one_way { "scroll" } else { "" }.into();
        let right = if self.filter.is_empty() {
            "bars compare with the biggest in the column".to_string()
        } else {
            format!("only names with \"{}\"", self.filter)
        };
        table::draw(c, x, area, &right, self.sort, &shown, &around, &top);
        if end > 0 {
            table::scrollbar(c, x.t, area, room, self.scroll, lines.len());
        }
        self.first = shown.into_iter().next().map(|r| r.key);
    }
}
