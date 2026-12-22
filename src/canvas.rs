//! A grid of colored characters, the shapes drawn on it, and its way to the terminal.
use crate::term::Key;
use crate::theme::{Rgb, Theme, ramp};
use std::fmt::Write;

/// What a click with the mouse does.
#[derive(Clone, Debug, PartialEq)]
pub enum Click {
    /// Marks everything with this name, to point it out to someone.
    Mark(String),
    /// The same as pressing this key.
    Press(Key),
    /// Sorts the list by this column.
    Sort(usize),
    /// Scrolls the list to this line.
    Scroll(usize),
}

/// What something looks like while it is marked.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Look {
    Filled,
    /// Parts of a bar keep their color.
    Bright,
    /// Whole panels get a heavy border.
    Framed,
}

#[derive(Clone, Debug)]
pub struct Spot {
    /// Where to click: x, y, width and height.
    area: (i32, i32, i32, i32),
    click: Click,
    look: Look,
}

/// What a click at this place does.
pub fn clicked(spots: &[Spot], x: i32, y: i32) -> Option<&Click> {
    // Smaller things are drawn on top of larger ones.
    spots.iter().rev().find(|s| inside(s.area, x, y)).map(|s| &s.click)
}

fn inside((left, top, w, h): (i32, i32, i32, i32), x: i32, y: i32) -> bool {
    (left..left + w).contains(&x) && (top..top + h).contains(&y)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cell {
    pub ch: char,
    pub fg: Rgb,
    pub bg: Rgb,
    pub bold: bool,
}

#[derive(Clone)]
pub struct Canvas {
    pub w: i32,
    pub h: i32,
    cells: Vec<Cell>,
    pub spots: Vec<Spot>,
}

/// One part of a stacked bar.
#[derive(Clone, Debug)]
pub struct Part {
    pub name: String,
    /// The name in the legend, where there is more room.
    pub long: String,
    pub value: f64,
    pub color: Rgb,
    pub label: String,
    /// The key of an app. Apps have bright colors and get dark text.
    pub app: Option<String>,
}

impl Part {
    /// What a click on it marks. An app is the same thing everywhere, and so is what has a line
    /// in the list. `kind` tells the others apart, because every bar has its own.
    pub fn mark(&self, kind: &str) -> String {
        match (&self.app, self.name.as_str()) {
            (Some(key), _) => app_name(key),
            (None, "zram" | "zswap" | "kernel" | "graphics driver" | "unassigned") => self.name.clone(),
            (None, name) => format!("{kind} {name}"),
        }
    }
}

/// The name everything that belongs to an app is marked with.
pub fn app_name(key: &str) -> String {
    format!("app {key}")
}

/// Program names are foreign text. Control characters could take over the terminal, and
/// wide characters would shift the rest of the line.
fn safe(ch: char) -> Option<char> {
    match ch as u32 {
        0x300..=0x36f | 0x200b..=0x200f | 0x202a..=0x202e | 0x2060..=0x206f | 0xfe00..=0xfe0f | 0xfeff => None,
        0x1100..=0x115f | 0x2e80..=0xa4cf | 0xac00..=0xd7a3 | 0xf900..=0xfaff | 0xfe30..=0xfe6f | 0xff00..=0xff60 | 0x1f000.. => {
            Some('?')
        }
        _ if ch.is_control() => Some('?'),
        _ => Some(ch),
    }
}

pub fn width(text: &str) -> i32 {
    text.chars().filter_map(safe).count() as i32
}

/// Bits of a braille character by row and column.
const DOTS: [[u32; 2]; 4] = [[0, 3], [1, 4], [2, 5], [6, 7]];

fn digit(ch: char) -> [&'static str; 5] {
    match ch {
        '0' => ["111", "101", "101", "101", "111"],
        '1' => ["110", "010", "010", "010", "111"],
        '2' => ["111", "001", "111", "100", "111"],
        '3' => ["111", "001", "111", "001", "111"],
        '4' => ["101", "101", "111", "001", "001"],
        '5' => ["111", "100", "111", "001", "111"],
        '6' => ["111", "100", "111", "101", "111"],
        '7' => ["111", "001", "001", "001", "001"],
        '8' => ["111", "101", "111", "101", "111"],
        '9' => ["111", "101", "111", "001", "111"],
        '.' => ["0", "0", "0", "0", "1"],
        _ => ["000", "000", "111", "000", "000"],
    }
}

fn mark(t: &Theme, cell: &mut Cell, look: Look) {
    match look {
        Look::Filled => {
            cell.bg = t.mark;
            if cell.ch.is_alphanumeric() || cell.ch.is_ascii_punctuation() || "·—°…×".contains(cell.ch) {
                (cell.fg, cell.bold) = (t.text, true);
            } else if cell.fg != t.track && cell.fg.contrast(t.mark) < 2.5 {
                cell.fg = cell.fg.mix(t.text, 0.6);
            }
        }
        Look::Bright => {
            cell.bg = cell.bg.mix(if t.is_light() { Rgb(0, 0, 0) } else { Rgb(255, 255, 255) }, 0.6);
            if cell.ch != '▕' {
                (cell.fg, cell.bold) = (t.on(cell.bg, t.text), true);
            }
        }
        Look::Framed => {
            let heavy = "─━│┃╭┏╮┓╰┗╯┛".chars().collect::<Vec<_>>();
            if let Some(pair) = heavy.chunks(2).find(|pair| pair[0] == cell.ch) {
                (cell.ch, cell.fg) = (pair[1], t.text);
            }
        }
    }
}

impl Canvas {
    pub fn new(w: i32, h: i32, theme: &Theme) -> Self {
        let empty = Cell { ch: ' ', fg: theme.text, bg: theme.background, bold: false };
        Canvas { w, h, cells: vec![empty; (w.max(0) * h.max(0)) as usize], spots: Vec::new() }
    }

    pub fn click(&mut self, area: (i32, i32, i32, i32), click: Click) {
        self.spots.push(Spot { area, click, look: Look::Filled });
    }

    /// Lets this area be marked under the given name.
    pub fn markable(&mut self, name: impl Into<String>, area: (i32, i32, i32, i32)) {
        self.click(area, Click::Mark(name.into()));
    }

    /// Every text that nothing else was said about can be marked too.
    pub fn texts_markable(&mut self) {
        let mut free: Vec<bool> = self.cells.iter().map(|c| !" ─│╭╮╰╯┃".contains(c.ch)).collect();
        for (x, y, w, h) in self.spots.iter().map(|s| s.area) {
            for j in y.max(0)..(y + h).min(self.h) {
                for i in x.max(0)..(x + w).min(self.w) {
                    free[(j * self.w + i) as usize] = false;
                }
            }
        }
        let mut found = Vec::new();
        for y in 0..self.h {
            let filled = |x: i32| x < self.w && free[(y * self.w + x) as usize];
            let mut x = 0;
            while x < self.w {
                let from = x;
                // One space belongs to the text, two end it.
                while filled(x) || (x > from && filled(x + 1)) {
                    x += 1;
                }
                if x > from {
                    found.push((from, y, x - from, 1));
                }
                x += 1;
            }
        }
        for area in found {
            self.markable(format!("text {} {}", area.0, area.1), area);
        }
    }

    /// Makes everything with this name stand out.
    pub fn mark(&mut self, t: &Theme, name: &str) {
        let spots = std::mem::take(&mut self.spots);
        for spot in spots.iter().filter(|s| matches!(&s.click, Click::Mark(n) if n == name)) {
            let (x, y, w, h) = spot.area;
            for j in y..y + h {
                for i in x..x + w {
                    if let Some(cell) = self.at(i, j) {
                        mark(t, cell, spot.look);
                        if i == x && cell.ch == ' ' && spot.look == Look::Filled {
                            (cell.ch, cell.fg) = ('▌', t.text);
                        }
                    }
                }
            }
        }
        self.spots = spots;
    }

    fn at(&mut self, x: i32, y: i32) -> Option<&mut Cell> {
        ((0..self.w).contains(&x) && (0..self.h).contains(&y)).then(|| &mut self.cells[(y * self.w + x) as usize])
    }

    pub fn row(&self, y: i32) -> &[Cell] {
        &self.cells[(y * self.w) as usize..((y + 1) * self.w) as usize]
    }

    /// Draws one character and keeps the background, or sets it.
    pub fn dot(&mut self, x: i32, y: i32, ch: char, fg: Rgb, bg: Option<Rgb>) {
        if let Some(cell) = self.at(x, y) {
            *cell = Cell { ch, fg, bg: bg.unwrap_or(cell.bg), bold: false };
        }
    }

    /// Returns the position after the text.
    pub fn put(&mut self, mut x: i32, y: i32, text: &str, fg: Rgb, bold: bool) -> i32 {
        for ch in text.chars().filter_map(safe) {
            if let Some(cell) = self.at(x, y) {
                *cell = Cell { ch, fg, bg: cell.bg, bold };
            }
            x += 1;
        }
        x
    }

    /// Text that ends before `x`.
    pub fn right(&mut self, x: i32, y: i32, text: &str, fg: Rgb, bold: bool) {
        self.put(x - width(text), y, text, fg, bold);
    }

    /// Text cut to at most `w` characters.
    pub fn clip(&mut self, x: i32, y: i32, text: &str, w: i32, fg: Rgb, bold: bool) -> i32 {
        if width(text) <= w {
            return self.put(x, y, text, fg, bold);
        }
        let cut: String = text.chars().filter_map(safe).take((w - 1).max(0) as usize).collect();
        if w > 0 { self.put(x, y, &format!("{}…", cut.trim_end()), fg, bold) } else { x }
    }

    pub fn fill(&mut self, x: i32, y: i32, w: i32, h: i32, bg: Rgb) {
        for j in y..y + h {
            for i in x..x + w {
                if let Some(cell) = self.at(i, j) {
                    *cell = Cell { ch: ' ', fg: cell.fg, bg, bold: false };
                }
            }
        }
    }

    /// Changes the background behind what is already there.
    pub fn shade(&mut self, x: i32, y: i32, w: i32, bg: Rgb) {
        for i in x..x + w {
            if let Some(cell) = self.at(i, y) {
                cell.bg = bg;
            }
        }
    }

    /// A panel with a border in a gradient, a title on the left and values on the right.
    /// A click on the title marks all of it, a click on a value only the value.
    #[allow(clippy::too_many_arguments)]
    pub fn card(&mut self, t: &Theme, x: i32, y: i32, w: i32, h: i32, title: &str, right: &str, colors: &[Rgb]) {
        self.fill(x, y, w, h, t.panel);
        let color = |i: i32, j: i32| {
            let at = f64::from(i) / f64::from(w) * 0.75 + f64::from(j) / f64::from(h) * 0.25;
            t.soft(ramp(colors, at), 0.12)
        };
        for i in 0..w {
            for j in [0, h - 1] {
                let ch = match (i, j) {
                    (0, 0) => '╭',
                    (0, _) => '╰',
                    (i, 0) if i == w - 1 => '╮',
                    (i, _) if i == w - 1 => '╯',
                    _ => '─',
                };
                self.dot(x + i, y + j, ch, color(i, j), None);
            }
        }
        for j in 1..h - 1 {
            self.dot(x, y + j, '│', color(0, j), None);
            self.dot(x + w - 1, y + j, '│', color(w, j), None);
        }
        let end = if title.is_empty() { x } else { self.put(x + 2, y, &format!(" {title} "), t.text, true) };
        let area = (x, y, w, h);
        for border in [(x, y, w, 1), (x, y + h - 1, w, 1), (x, y, 1, h), (x + w - 1, y, 1, h)] {
            self.spots.push(Spot { area: border, click: Click::Mark(format!("panel {title}")), look: Look::Framed });
        }
        self.markable(format!("panel {title}"), (x + 2, y, end - x - 2, 1));
        if !right.is_empty() && x + w - 4 - width(right) > end {
            self.right(x + w - 2, y, &format!(" {right} "), t.label, false);
            let mut at = x + w - 3 - width(right);
            for (i, value) in right.split("   ").enumerate() {
                self.markable(format!("{title} {i}"), (at, area.1, width(value), 1));
                at += width(value) + 3;
            }
        }
    }

    /// Digits three lines high. Returns the position after them.
    pub fn digits(&mut self, x: i32, y: i32, text: &str, colors: [Rgb; 2]) -> i32 {
        let total: i32 = text.chars().map(|c| digit(c)[0].len() as i32 + 1).sum::<i32>().max(2) - 1;
        let mut at = x;
        for ch in text.chars() {
            let shape = digit(ch);
            let w = shape[0].len();
            for line in 0..3 {
                for i in 0..w {
                    let on = |row: usize| shape.get(row).is_some_and(|r| r.as_bytes()[i] == b'1');
                    let ch = match (on(line * 2), on(line * 2 + 1)) {
                        (true, true) => '█',
                        (true, false) => '▀',
                        (false, true) => '▄',
                        _ => continue,
                    };
                    let color = ramp(&colors, f64::from(at - x + i as i32) / f64::from(total));
                    self.dot(at + i as i32, y + line as i32, ch, color, None);
                }
            }
            at += w as i32 + 1;
        }
        at
    }

    /// Two values per character, the newest on the right.
    #[allow(clippy::too_many_arguments)]
    pub fn graph(&mut self, x: i32, y: i32, w: i32, h: i32, values: &[f64], top: f64, colors: &[Rgb], empty: Rgb) {
        let columns = w * 2;
        let height = |i: i32| {
            let at = values.len() as i32 - columns + i;
            let value = if at >= 0 { values[at as usize] } else { 0.0 };
            let dots = (value / top * f64::from(h * 4)).clamp(0.0, f64::from(h * 4));
            // Something that is not zero is never drawn as zero.
            if value > top * 0.002 { dots.round().max(1.0) as i32 } else { 0 }
        };
        for i in 0..w {
            let pair = [height(i * 2), height(i * 2 + 1)];
            for j in 0..h {
                let mut bits = 0;
                for (line, bit) in DOTS.iter().enumerate() {
                    let above = (h - 1 - j) * 4 + 3 - line as i32;
                    for side in 0..2 {
                        if pair[side] > above {
                            bits |= 1 << bit[side];
                        }
                    }
                }
                if bits != 0 {
                    let color = ramp(colors, (f64::from(h - 1 - j) + 0.5) / f64::from(h));
                    self.dot(x + i, y + j, char::from_u32(0x2800 + bits).unwrap_or(' '), color, None);
                } else if j == h - 1 {
                    self.dot(x + i, y + j, '⣀', empty, None);
                }
            }
        }
    }

    /// A thin bar that glows at its end.
    #[allow(clippy::too_many_arguments)]
    pub fn bar(&mut self, t: &Theme, x: i32, y: i32, w: i32, share: f64, color: Rgb) {
        let on = ((share * f64::from(w)).round() as i32).max(i32::from(share > 0.004)).min(w);
        for i in 0..w {
            let color = match i {
                _ if i >= on => t.track,
                _ if i == on - 1 => color.mix(t.text, 0.4),
                _ => t.soft(color, 0.5).mix(color, f64::from(i + 1) / f64::from(on)),
            };
            self.dot(x + i, y, '━', color, None);
        }
    }

    /// Parts side by side, with their names where there is room. `kind` tells the parts of
    /// several bars apart when they are marked.
    #[allow(clippy::too_many_arguments)]
    pub fn stack(&mut self, t: &Theme, x: i32, y: i32, w: i32, h: i32, parts: &[Part], total: f64, kind: &str) {
        self.fill(x, y, w, h, t.track);
        let (mut sum, mut from) = (0.0, 0);
        for part in parts {
            sum += part.value;
            let to = ((sum / total * f64::from(w)).round() as i32).min(w);
            let len = to - from;
            if len <= 0 {
                continue;
            }
            let area = (x + from, y, len, h);
            self.spots.push(Spot { area, click: Click::Mark(part.mark(kind)), look: Look::Bright });
            // Away from the color of the text, which has to stay readable.
            let to_edge = if t.is_light() { part.color.mix(t.text, 0.3) } else { part.color.mix(t.background, 0.45) };
            for j in 0..h {
                let shade = if h > 1 { (f64::from(j) + 0.5) / f64::from(h) } else { 0.15 };
                self.fill(x + from, y + j, len, 1, part.color.mix(to_edge, shade));
                self.dot(x + to - 1, y + j, '▕', t.background, None);
            }
            let ink = t.on(part.color, if part.app.is_some() { t.ink } else { t.text });
            if len >= width(&part.name) + 2 {
                self.put(x + from + 1, y, &part.name, ink, true);
            } else if len >= 6 {
                self.clip(x + from + 1, y, &part.name, len - 2, ink, true);
            }
            if h > 1 && len >= width(&part.label) + 2 {
                self.put(x + from + 1, y + 1, &part.label, ink, false);
            }
            from = to;
        }
    }

    /// Terminal codes that turn `old` into this picture.
    pub fn changes(&self, old: Option<&Canvas>, true_color: bool) -> String {
        let old = old.filter(|o| o.w == self.w && o.h == self.h);
        let mut out = String::from("\x1b[?2026h");
        if old.is_none() {
            out.push_str("\x1b[0m\x1b[2J");
        }
        let (mut fg, mut bg, mut bold, mut next) = (None, None, None, None);
        for (i, cell) in self.cells.iter().enumerate() {
            if old.is_some_and(|o| o.cells[i] == *cell) {
                continue;
            }
            if next != Some(i) || i % self.w as usize == 0 {
                let _ = write!(out, "\x1b[{};{}H", i / self.w as usize + 1, i % self.w as usize + 1);
            }
            next = Some(i + 1);
            if bold != Some(cell.bold) {
                out.push_str(if cell.bold { "\x1b[1m" } else { "\x1b[22m" });
                bold = Some(cell.bold);
            }
            // The text color does not matter for a space.
            if fg != Some(cell.fg) && cell.ch != ' ' {
                color(&mut out, 38, cell.fg, true_color);
                fg = Some(cell.fg);
            }
            if bg != Some(cell.bg) {
                color(&mut out, 48, cell.bg, true_color);
                bg = Some(cell.bg);
            }
            out.push(cell.ch);
        }
        out.push_str("\x1b[?2026l");
        out
    }
}

fn color(out: &mut String, kind: u8, c: Rgb, true_color: bool) {
    let _ = if true_color {
        write!(out, "\x1b[{kind};2;{};{};{}m", c.0, c.1, c.2)
    } else {
        write!(out, "\x1b[{kind};5;{}m", xterm(c))
    };
}

/// The nearest of the 256 colors every terminal has.
fn xterm(c: Rgb) -> u8 {
    const STEPS: [i32; 6] = [0, 95, 135, 175, 215, 255];
    let nearest = |v: u8| (0..6).min_by_key(|i| (STEPS[*i] - i32::from(v)).abs()).unwrap_or(0);
    let distance =
        |r: i32, g: i32, b: i32| (r - i32::from(c.0)).pow(2) + (g - i32::from(c.1)).pow(2) + (b - i32::from(c.2)).pow(2);
    let (r, g, b) = (nearest(c.0), nearest(c.1), nearest(c.2));
    let gray = ((i32::from(c.0) + i32::from(c.1) + i32::from(c.2)) / 3 - 3).clamp(0, 230) / 10;
    let level = 8 + gray * 10;
    if distance(level, level, level) < distance(STEPS[r], STEPS[g], STEPS[b]) {
        232 + gray as u8
    } else {
        (16 + 36 * r + 6 * g + b) as u8
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn theme() -> Theme {
        Theme::all(None).0.remove(0)
    }

    #[test]
    fn foreign_text_cannot_control_the_terminal() {
        let t = theme();
        let mut c = Canvas::new(20, 1, &t);
        c.put(0, 0, "a\x1b[2Jb\n漢e\u{301}", t.text, false);
        let text: String = c.row(0).iter().map(|c| c.ch).collect();
        assert_eq!(text.trim_end(), "a?[2Jb??e");
        assert_eq!(width("漢e\u{301}"), 2);
    }

    #[test]
    fn only_changes_are_sent() {
        let t = theme();
        let a = Canvas::new(40, 5, &t);
        let mut b = a.clone();
        b.put(3, 2, "hi", t.text, false);
        let codes = b.changes(Some(&a), true);
        assert!(codes.contains("\x1b[3;4H") && codes.contains("hi") && codes.len() < 90, "{codes:?}");
        assert!(a.changes(Some(&a), true).len() < 20);
    }

    #[test]
    fn drawing_outside_is_ignored() {
        let t = theme();
        let mut c = Canvas::new(10, 3, &t);
        c.card(&t, -5, -5, 40, 20, "x", "y", &t.main);
        c.graph(5, 1, 20, 9, &[1.0; 50], 1.0, &t.cpu, t.track);
        c.right(3, 1, "longer than that", t.text, false);
        c.clip(0, 0, "abc", 0, t.text, false);
    }

    #[test]
    fn stacked_parts_fill_exactly_their_share() {
        let t = theme();
        let mut c = Canvas::new(100, 1, &t);
        let part =
            |value| Part { name: String::new(), long: String::new(), value, color: t.other, label: String::new(), app: None };
        c.stack(&t, 0, 0, 100, 1, &[part(12.4), part(12.4), part(25.2)], 100.0, "");
        assert_eq!(c.row(0).iter().filter(|c| c.bg != t.track).count(), 50);
    }

    #[test]
    fn colors_for_simple_terminals() {
        assert_eq!(xterm(Rgb(255, 0, 0)), 196);
        assert_eq!(xterm(Rgb(128, 128, 128)), 244);
    }
}
