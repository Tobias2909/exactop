//! Checks the finished screen: that every size works and that what is shown adds up.
use exactop::Paths;
use exactop::canvas::Canvas;
use exactop::collect::{Collector, Update, Wanted};
use exactop::config::Config;
use exactop::history::History;
use exactop::term::Key;
use exactop::ui::{Action, Ui, View};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// Real data of this computer, with all single processes.
fn view() -> View {
    let collector = Collector::start(Paths::default()).unwrap();
    collector.want(Wanted::All);
    let mut history = History::default();
    let mut view: Option<View> = None;
    let start = Instant::now();
    loop {
        for update in collector.updates() {
            match update {
                Update::Frame(frame, places) => {
                    history.add(&frame);
                    view = Some(View { frame: *frame, history: history.clone(), processes: None, places, taken: Instant::now() });
                }
                // Load is only known once every process was seen twice.
                Update::Processes(wanted, list) => {
                    if let (Some(v), true) = (&mut view, list.iter().any(|p| p.cpu.is_some()) && history.len() >= 3) {
                        v.processes = Some((wanted, list));
                        return view.unwrap();
                    }
                }
            }
        }
        assert!(start.elapsed() < Duration::from_secs(20), "no data");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn ui() -> Ui {
    Ui::new(Config::default(), None)
}

fn lines(c: &Canvas) -> Vec<Vec<char>> {
    (0..c.h).map(|y| c.row(y).iter().map(|c| c.ch).collect()).collect()
}

/// Words of a line with the position they end at.
fn words(line: &[char]) -> BTreeMap<usize, String> {
    let mut found: BTreeMap<usize, String> = BTreeMap::new();
    let mut word = String::new();
    for (x, ch) in line.iter().chain([&' ']).enumerate() {
        if *ch != ' ' {
            word.push(*ch);
        } else if !word.is_empty() {
            found.insert(x, std::mem::take(&mut word));
        }
    }
    found
}

/// Adds up every column of the list and compares it with the line "Total".
fn check_sums(c: &Canvas, title: &str) {
    let lines = lines(c);
    let text = |line: &[char]| line.iter().collect::<String>();
    let first = lines.iter().position(|l| text(l).contains(title)).unwrap_or_else(|| panic!("no list \"{title}\"")) + 2;
    let last = lines.iter().rposition(|l| text(l).contains(" Total ")).expect("no total");
    let mut checked = 0;
    for (end, total) in words(&lines[last]).into_iter().filter(|(_, w)| w.ends_with(|c: char| c.is_ascii_digit() || c == '%')) {
        let cells: Vec<String> = lines[first..last].iter().filter_map(|l| words(l).remove(&end)).collect();
        // Unknown values are allowed to be missing in the sum, but then it proves nothing.
        if cells.iter().any(|c| c == "—") {
            continue;
        }
        let number = |s: &str| s.trim_start_matches('~').trim_end_matches('%').parse::<f64>().ok();
        let sum: f64 = cells.iter().filter_map(|c| number(c)).sum();
        let digits = total.trim_end_matches('%').split_once('.').map_or(0, |(_, d)| d.len() as i32);
        // Every line is rounded on its own, and "·" hides up to one last digit.
        let allowed = 10_f64.powi(-digits) * 0.75 * cells.len() as f64;
        let total = number(&total).unwrap();
        println!("{title}, column at {end}: lines {sum:.2}, total {total:.2}, allowed {allowed:.2}");
        assert!((sum - total).abs() <= allowed, "{title}: the lines add up to {sum:.2}, the total says {total:.2}");
        checked += 1;
    }
    assert!(checked >= 3, "only {checked} columns could be checked");
}

#[test]
fn every_column_on_the_screen_adds_up() {
    let v = view();
    let mut ui = ui();
    for (w, h) in [(223, 57), (160, 45), (120, 35)] {
        check_sums(&ui.draw(Some(&v), None, w, h), " Apps ");
    }
    // Also in the middle of the list, and with only some of the apps.
    for _ in 0..3 {
        ui.key(Key::PageDown, Some(&v));
    }
    check_sums(&ui.draw(Some(&v), None, 160, 45), " Apps ");
    for key in [Key::Char('/'), Key::Char('e'), Key::Enter] {
        ui.key(key, Some(&v));
    }
    check_sums(&ui.draw(Some(&v), None, 223, 57), " Apps ");
    ui.key(Key::Tab, Some(&v));
    check_sums(&ui.draw(Some(&v), None, 223, 57), " All processes ");
}

#[test]
fn every_size_theme_and_view_can_be_drawn() {
    let v = view();
    let mut ui = ui();
    let views = [Key::Esc, Key::Tab, Key::Char('d'), Key::Char('d'), Key::Enter, Key::Char('?'), Key::Esc, Key::Char('/')];
    for key in views {
        assert_eq!(ui.key(key, Some(&v)), Action::Nothing);
        for w in (0..300).step_by(7) {
            for h in (0..100).step_by(9) {
                let c = ui.draw(Some(&v), None, w, h);
                assert_eq!((c.w, c.h), (w, h));
            }
        }
    }
    let mut ui = self::ui();
    let start = ui.draw(Some(&v), None, 200, 60).changes(None, true);
    for _ in 1..ui.theme_names().len() {
        ui.key(Key::Char('t'), Some(&v));
        assert_ne!(ui.draw(Some(&v), None, 200, 60).changes(None, true), start);
    }
    ui.key(Key::Char('t'), Some(&v));
    assert_eq!(ui.draw(None, None, 200, 60).h, 60);
}

#[test]
fn a_selected_row_stays_where_it_is() {
    let mut v = view();
    let mut ui = ui();
    ui.draw(Some(&v), None, 223, 57);
    ui.key(Key::Down, Some(&v));
    ui.key(Key::Down, Some(&v));
    let find =
        |c: &Canvas, name: &str| lines(c).iter().rposition(|l| l.iter().collect::<String>().contains(&format!("● {name} ")));
    let mut by_ram: Vec<_> = v.frame.apps.iter().map(|a| (a.used, a.name.clone())).collect();
    by_ram.sort();
    let second = by_ram[by_ram.len() - 2].1.clone();
    let before = find(&ui.draw(Some(&v), None, 223, 57), &second);
    assert!(before.is_some());
    // Everything changes, but the order only does after nothing is selected any more.
    v.frame.apps.iter_mut().for_each(|a| a.used = if a.name == second { 1 << 34 } else { a.used });
    assert_eq!(find(&ui.draw(Some(&v), None, 223, 57), &second), before);
}
