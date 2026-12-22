//! Checks the finished screen: that every size works and that what is shown adds up.
use exactop::Paths;
use exactop::canvas::{Canvas, Click};
use exactop::collect::{Collector, ProcessUse};
use exactop::config::Config;
use exactop::frame::{Cause, Rate, SmallWork};
use exactop::gpu::Gpu;
use exactop::history::History;
use exactop::term::Key;
use exactop::ui::{Action, Ui, View};
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

/// Real data of this computer.
fn view() -> View {
    let collector = Collector::start(Paths::default(), Duration::from_secs(1)).unwrap();
    let mut history = History::default();
    let start = Instant::now();
    loop {
        for update in collector.updates() {
            history.add(&update.frame, update.every);
            if history.len() >= 3 {
                return View::new(update, history);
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
        // Programs are already part of the app above them.
        let apps = lines[first..last].iter().filter(|l| !matches!(l[4], '├' | '└'));
        let cells: Vec<String> = apps.filter_map(|l| words(l).remove(&end)).collect();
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
        check_sums(&ui.draw(Some(&v), None, 160, 45), " Apps ");
    }
    for key in [Key::Char('/'), Key::Char('e'), Key::Enter] {
        ui.key(key, Some(&v));
    }
    check_sums(&ui.draw(Some(&v), None, 223, 57), " Apps ");
    ui.key(Key::Tab, Some(&v));
    check_sums(&ui.draw(Some(&v), None, 223, 57), " All processes ");
    ui.key(Key::Char('f'), Some(&v));
    check_sums(&ui.draw(Some(&v), None, 223, 57), " All processes ");
    ui.key(Key::Char('f'), Some(&v));
    for _ in 0..3 {
        ui.key(Key::PageDown, Some(&v));
        check_sums(&ui.draw(Some(&v), None, 223, 57), " All processes ");
    }
}

#[test]
fn every_size_theme_and_view_can_be_drawn() {
    let v = view();
    let mut ui = ui();
    let views = [
        Key::Esc,
        Key::End,
        Key::Down,
        Key::Tab,
        Key::Left,
        Key::End,
        Key::WheelUp,
        Key::Char('f'),
        Key::Char('6'),
        Key::Char('3'),
        Key::Char('1'),
        Key::Char('d'),
        Key::Char('d'),
        Key::Enter,
        Key::Char('?'),
        Key::Esc,
        Key::Char('/'),
    ];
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
fn every_width_is_used() {
    let mut v = view();
    for d in &mut v.frame.disks {
        (d.model, d.size, d.spins) = (Some("TOSHIBA EXAMPLE".into()), 6_000_000_000_000, true);
    }
    for all in [false, true] {
        let mut ui = ui();
        if all {
            ui.key(Key::Tab, Some(&v));
        }
        for w in 110..450 {
            let c = ui.draw(Some(&v), None, w, 60);
            // The last title of the list stands at its right border.
            let title: String = c.row(place(&c, "disk read", 0).1).iter().map(|c| c.ch).collect();
            let end = title.chars().count() - title.chars().rev().skip_while(|c| " │".contains(*c)).count();
            assert!(end <= 9, "at a width of {w} the last {end} characters are empty: {title}");
            if !v.frame.disks.is_empty() {
                place(&c, "Toshiba 6 TB HDD", 0);
            }
        }
    }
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

/// The view with three more programs in its largest app: two equal ones and a small one.
fn with_games() -> (View, String) {
    let mut v = view();
    let app = v.frame.apps.iter().max_by_key(|a| a.used).unwrap().clone();
    let game = |pid, program: &str, used| ProcessUse {
        pid,
        start: u64::MAX,
        program: program.into(),
        arguments: format!("--level {pid}"),
        app: app.key.clone(),
        used,
        cached: 0,
        swap: 0,
        cpu: Some(0.0),
        io: None,
    };
    v.processes.extend([
        game(9_000_001, "game", 3 << 29),
        game(9_000_002, "game", 3 << 28),
        game(9_000_003, "tinytool", 1 << 20),
    ]);
    v.frame.apps.iter_mut().filter(|a| a.key == app.key).for_each(|a| a.used = 1 << 34);
    (v, app.name)
}

/// The list as text, one string per line.
fn text(ui: &mut Ui, v: &View) -> Vec<String> {
    let lines = lines(&ui.draw(Some(v), None, 223, 57));
    lines.iter().skip(27).map(|l| l.iter().collect()).collect()
}

#[test]
fn programs_started_by_an_app_are_shown_below_it() {
    let (mut v, app) = with_games();
    let mut ui = ui();
    let find = |lines: &[String], what: &str| lines.iter().position(|l| l.contains(what));
    let list = text(&mut ui, &v);
    let first = find(&list, "9000001").expect("the first game is missing");
    let second = find(&list, "9000002").expect("the second game is missing");
    assert!(first < second && list[first].contains(" game ") && list[first].contains("1.50") && list[second].contains("0.75"));
    assert!(find(&list, &format!("● {app} ")).is_some_and(|at| at < first));
    // Small ones only when searched for, or in the list of all processes.
    assert_eq!(find(&list, "tinytool"), None);
    for key in "/tinytool".chars() {
        ui.key(Key::Char(key), Some(&v));
    }
    let list = text(&mut ui, &v);
    assert!(find(&list, "9000003").is_some() && find(&list, "9000001").is_none(), "{list:#?}");
    assert!(find(&list, &format!("● {app} ")).is_some());
    ui.key(Key::Esc, Some(&v));
    ui.key(Key::Tab, Some(&v));
    assert!(find(&text(&mut ui, &v), "game --level 9000002").is_some());
    ui.key(Key::Tab, Some(&v));

    // Folded, equal programs share a line.
    ui.key(Key::Left, Some(&v));
    let list = text(&mut ui, &v);
    let folded = find(&list, "game ×2").expect("not folded");
    assert!(list[folded].contains("2.25") && find(&list, "9000001").is_none());
    ui.key(Key::Right, Some(&v));
    assert!(find(&text(&mut ui, &v), "9000001").is_some());

    // One that ended must not keep its old values.
    v.processes.retain(|p| p.pid != 9_000_001);
    let list = text(&mut ui, &v);
    let ended = list.iter().find(|l| l.contains(" ended ")).expect("the line should stay for a moment");
    assert!(ended.contains(" game ") && !ended.contains(|c: char| c.is_ascii_digit()), "{ended}");
}

#[test]
fn every_app_and_process_can_be_scrolled_to() {
    let v = view();
    for (tab, key) in [(false, Key::PageDown), (false, Key::WheelDown), (true, Key::PageDown), (true, Key::Down)] {
        let mut ui = ui();
        if tab {
            ui.key(Key::Tab, Some(&v));
        }
        let mut seen = BTreeSet::new();
        let mut before = Vec::new();
        for _ in 0..5000 {
            let now = text(&mut ui, &v);
            // The selection has a color, so the text alone does not change with every step.
            if key != Key::Down && now == before {
                break;
            }
            seen.extend(now.iter().flat_map(|l| l.split_whitespace()).map(String::from));
            before = now;
            if key == Key::Down && seen.len() > 1 && before.iter().any(|l| l.contains("↑ ") && l.contains(" scroll ")) {
                break;
            }
            ui.key(key, Some(&v));
        }
        for app in &v.frame.apps {
            let word = app.name.split_whitespace().next().unwrap().chars().take(12).collect::<String>();
            assert!(seen.iter().any(|w| w.starts_with(&word)), "{key:?}: {} was never shown", app.name);
        }
        let missing: Vec<_> = v.processes.iter().filter(|p| tab && !seen.contains(&p.pid.to_string())).collect();
        assert!(missing.is_empty(), "{key:?}: {} of {} processes were never shown", missing.len(), v.processes.len());
    }
}

#[test]
fn the_line_below_the_list_says_where_the_other_apps_are() {
    let v = view();
    let mut ui = ui();
    let numbers = |ui: &mut Ui| {
        let list = text(ui, &v);
        let line = list.iter().find(|l| l.contains(" more apps ")).expect("no line for the other apps");
        let after =
            |arrow: &str| line.split_once(arrow).map_or(0, |(_, r)| r.split_whitespace().next().unwrap().parse().unwrap());
        let shown = list.iter().skip(1).take_while(|l| !l.contains(" more apps ")).filter(|l| l.contains("● ")).count();
        (after("↑ "), after("↓ "), shown)
    };
    let (above, below, shown) = numbers(&mut ui);
    assert_eq!((above, below + shown), (0, v.frame.apps.len()));
    // The programs of the first app can fill many lines, so it takes a while until one is above.
    let middle = (0..100).find_map(|_| {
        ui.key(Key::WheelDown, Some(&v));
        Some(numbers(&mut ui)).filter(|(above, ..)| *above > 0)
    });
    let (above, below, shown) = middle.expect("nothing is ever above");
    assert!(below > 0);
    assert_eq!(above + below + shown, v.frame.apps.len());
    ui.key(Key::End, Some(&v));
    let (above, below, shown) = numbers(&mut ui);
    assert_eq!((above + shown, below), (v.frame.apps.len(), 0));
}

#[test]
fn apps_and_their_programs_can_be_sorted_by_name() {
    let (v, app) = with_games();
    let mut ui = ui();
    let title = place(&ui.draw(Some(&v), None, 223, 57), " name ", 27);
    ui.key(Key::Click(title.0 + 1, title.1), Some(&v));
    let list = text(&mut ui, &v);
    assert!(list.iter().any(|l| l.contains(" name ▲ ")) && !list.iter().any(|l| l.contains('▼')));
    let mut expected: Vec<String> = v.frame.apps.iter().map(|a| a.name.to_lowercase()).collect();
    expected.sort();
    let mut seen: Vec<String> = Vec::new();
    for _ in 0..200 {
        for line in text(&mut ui, &v).iter().filter(|l| l.starts_with("│ ● ")) {
            let name = line.chars().skip(4).take(31).collect::<String>().split(" ×").next().unwrap().trim().to_lowercase();
            if expected.contains(&name) && !seen.contains(&name) {
                seen.push(name);
            }
        }
        ui.key(Key::WheelDown, Some(&v));
    }
    assert!(seen.len() > 10 && seen.is_sorted(), "{seen:?}");
    // The key goes there too, after the last column and before the first.
    let mut ui = self::ui();
    let sorted: Vec<bool> = (0..9)
        .map(|_| {
            ui.key(Key::Char('s'), Some(&v));
            text(&mut ui, &v).iter().any(|l| l.contains(" name ▲ "))
        })
        .collect();
    let columns = if v.frame.gpus.is_empty() { 6 } else { 8 };
    assert_eq!(sorted.iter().position(|s| *s), Some(columns - 1));
    // Every program of an app, also from A to Z.
    ui = self::ui();
    ui.key(Key::Tab, Some(&v));
    ui.key(Key::Click(title.0 + 1, title.1), Some(&v));
    for key in "/--level".chars() {
        ui.key(Key::Char(key), Some(&v));
    }
    let list = text(&mut ui, &v);
    let at = |what: &str| list.iter().position(|l| l.contains(what)).unwrap_or_else(|| panic!("no {what} in {app}: {list:#?}"));
    assert!(at("9000001") < at("9000002") && at("9000002") < at("9000003"));
}

/// What is not known, only partly known or too little must not look like something else.
#[test]
fn unknown_and_small_values_say_so() {
    let (mut v, app) = with_games();
    let gib = 1_u64 << 30;
    let at = v.frame.apps.iter().position(|a| a.name == app).unwrap();
    let key = v.frame.apps[at].key.clone();
    v.frame.gpus = vec![Gpu { percent: Some(50), vram_used: Some(9 * gib), vram_total: Some(16 * gib), ..Gpu::default() }];
    v.frame.apps.iter_mut().for_each(|a| (a.vram, a.gpu, a.cached) = (0, 0.0, 0));
    v.frame.apps[at].cached = gib / 4;
    v.processes.iter_mut().for_each(|p| p.cached = 3 * gib);
    let line = |v: &View, what: &str| {
        let list = text(&mut ui(), v);
        let found = list.iter().find(|l| l.contains(what)).unwrap_or_else(|| panic!("no {what:?} in {list:#?}"));
        found.split_whitespace().map(String::from).collect::<Vec<_>>()
    };
    let shows = |v: &View, what: &str, text: &str| line(v, what).iter().any(|w| w == text);
    // A program cannot have more of its app's cache than there is.
    assert!(shows(&v, " 9000001 ", "~0.25") && !shows(&v, " 9000001 ", "~3.00"));
    // Nothing is known about its use of the card, then only about a part of it.
    let name = format!("● {app} ");
    assert!(!shows(&v, &name, "—"));
    v.frame.apps[at].gpu_partly = true;
    v.frame.gpus[0].hidden = [9_000_001].into();
    let unknown = |v: &View, what: &str| line(v, what).iter().filter(|w| *w == "—").count();
    let traffic = if v.frame.apps[at].io.is_none() { 2 } else { 0 };
    assert_eq!((unknown(&v, &name), unknown(&v, " 9000001 ")), (2 + traffic, 4));
    v.frame.apps[at].vram = 3 * gib;
    assert!(shows(&v, &name, "~3.00"));

    // Too little for a number is also too little for a bar.
    v.frame.apps[at].gpu_partly = false;
    let bars = |v: &View| {
        let c = ui().draw(Some(v), None, 223, 57);
        let (from, y) = (place(&c, " GPU ", 27).0 as usize, place(&c, &name, 27).1);
        c.row(y)[from + 1..from + 7].iter().map(|c| c.fg).collect::<Vec<_>>()
    };
    let none = bars(&v);
    v.frame.apps[at].gpu = 0.4;
    assert_eq!(bars(&v), none);
    v.frame.apps[at].gpu = 0.6;
    assert_ne!(bars(&v), none);

    // A disk that works without moving much says what it does.
    assert_eq!(v.processes.iter().find(|p| p.pid == 9_000_001).unwrap().app, key);
    for (work, says) in [(SmallWork::Trim, "TRIM"), (SmallWork::Saves, "small saves"), (SmallWork::Requests, "small requests")] {
        for d in &mut v.frame.disks {
            (d.rate, d.busy, d.small_work) = (Some(Rate { read: 0.0, write: 4e4 }), Some(32.0), work);
            d.causes = vec![(Cause::Unassigned, Rate { read: 0.0, write: 4e4 })];
        }
        if !v.frame.disks.is_empty() {
            place(&ui().draw(Some(&v), None, 223, 57), says, 15);
        }
    }

    let has = |v: &View, what: &str| {
        lines(&ui().draw(Some(v), None, 223, 57)).iter().any(|l| l.iter().collect::<String>().contains(what))
    };
    // The graphics inside the processor are no second card.
    v.frame.gpus[0].celsius = Some(50);
    v.frame.gpus.push(Gpu { celsius: Some(40), inside: true, ..Gpu::default() });
    assert!(has(&v, "iGPU ") && !has(&v, "GPU 2 "));
    v.frame.gpus[1].inside = false;
    assert!(!has(&v, "iGPU ") && has(&v, "GPU 2 "));

    // Compressed swap has a line, but only the kind there is.
    for (zram, zswap) in [(gib, 0), (0, gib), (0, 0)] {
        let m = v.frame.mem.as_mut().unwrap();
        (m.zram, m.zswap, m.zswapped, m.swap_used) = (zram, zswap, zswap * 3, 5 * gib);
        assert_eq!((has(&v, "● zram  "), has(&v, "● zswap  ")), (zram > 0, zswap > 0));
        assert_eq!((has(&v, "3.0 GiB in zswap"), has(&v, "2.0 GiB on disk")), (zswap > 0, zswap > 0));
        assert_eq!(has(&v, " zswap  "), zswap > 0);
    }

    // The RAM zswap takes is split into the apps, the closed ones and the rest.
    v.frame.apps.iter_mut().for_each(|a| a.zswap = 0);
    v.frame.apps[at].zswap = gib / 2;
    v.frame.closed_zswap = gib / 8;
    v.frame.mem.as_mut().unwrap().zswap = gib;
    let mut u = ui();
    let c = u.draw(Some(&v), None, 223, 57);
    let (x, y) = place(&c, " zswap  ", 27);
    let column = |c: &Canvas, name: &str| {
        let line = place(c, name, y as usize + 1).1;
        c.row(line)[x as usize - 1..x as usize + 6].iter().map(|c| c.ch).collect::<String>().trim().to_string()
    };
    let values = [&name, " closed apps ", " zswap  ", " unassigned ", " Total "].map(|n| column(&c, n));
    assert_eq!(values, ["0.50", "0.12", "·", "0.38", "1.00"]);
    // A click on the title brings the app that needs the most to the top.
    u.key(Key::Click(x + 2, y), Some(&v));
    let c = u.draw(Some(&v), None, 223, 57);
    assert_eq!((place(&c, "zswap ▼", 27).1, place(&c, &name, 27).1), (y, y + 1));
    // The kernel does not count it for the single processes of an app.
    assert_eq!(column(&c, " 9000001 "), "—");
}

/// Where a text is on the screen.
fn place(c: &Canvas, what: &str, from: usize) -> (i32, i32) {
    let what: Vec<char> = what.chars().collect();
    let found =
        lines(c).iter().enumerate().skip(from).find_map(|(y, l)| Some((l.windows(what.len()).position(|w| w == what)?, y)));
    let (x, y) = found.unwrap_or_else(|| panic!("no {what:?} on the screen"));
    (x as i32, y as i32)
}

#[test]
fn everything_on_the_screen_can_be_clicked() {
    let v = view();
    for keys in [&[][..], &[Key::Tab], &[Key::Enter], &[Key::Char('d')], &[Key::Char('/')], &[Key::Char('f')]] {
        for (w, h) in [(223, 57), (112, 33)] {
            let mut ui = ui();
            ui.draw(Some(&v), None, w, h);
            keys.iter().for_each(|key| _ = ui.key(*key, Some(&v)));
            let c = ui.draw(Some(&v), None, w, h);
            for (y, line) in lines(&c).iter().enumerate() {
                for (x, ch) in line.iter().enumerate() {
                    let open = *ch != ' ' && ui.at(x as i32, y as i32).is_none();
                    assert!(!open, "{keys:?} at {w}x{h}: {ch:?} at {x},{y} in {:?}", line.iter().collect::<String>());
                }
            }
        }
    }
}

#[test]
fn a_click_marks_one_thing_until_the_next_click() {
    let v = view();
    let mut ui = ui();
    let plain = ui.draw(Some(&v), None, 223, 57);
    let changed = |c: &Canvas| -> BTreeSet<i32> { (0..57).filter(|y| c.row(*y) != plain.row(*y)).collect() };
    let disk = place(&plain, " busy ", 0).1 + 1;
    let total = place(&plain, " Total ", 0).1;
    // A core, a temperature, a fan, a disk and the total.
    let things = [(170, place(&plain, "Core ", 0).1 + 2), (75, disk + 1), (100, disk + 1), (130, disk + 1), (6, total)];
    for (x, y) in things {
        ui.key(Key::Click(x, y), Some(&v));
        let c = ui.draw(Some(&v), None, 223, 57);
        // The last line says that Esc now clears.
        assert_eq!(changed(&c), BTreeSet::from([y, 56]), "after a click at {x},{y}");
        assert!(matches!(ui.at(x, y), Some(Click::Mark(_))));
    }
    // The same place again, or Esc, takes the mark away.
    ui.key(Key::Click(6, total), Some(&v));
    assert_eq!(changed(&ui.draw(Some(&v), None, 223, 57)), BTreeSet::new());
    for (x, y) in [(10, 29), (170, 12)] {
        ui.key(Key::Click(x, y), Some(&v));
        ui.draw(Some(&v), None, 223, 57);
        ui.key(Key::Esc, Some(&v));
        assert_eq!(changed(&ui.draw(Some(&v), None, 223, 57)), BTreeSet::new());
    }
    // Two quick clicks open an app.
    ui.key(Key::Click(10, 29), Some(&v));
    ui.draw(Some(&v), None, 223, 57);
    ui.key(Key::Click(10, 29), Some(&v));
    place(&ui.draw(Some(&v), None, 223, 57), "shared, kernel, ended", 30);
}

#[test]
fn an_app_is_marked_everywhere() {
    let v = view();
    let start = |first: &[Key]| {
        let mut ui = ui();
        let plain = ui.draw(Some(&v), None, 223, 57);
        first.iter().for_each(|key| _ = ui.key(*key, Some(&v)));
        let c = ui.draw(Some(&v), None, 223, 57);
        (ui, plain, c)
    };
    let changed = |a: &Canvas, b: &Canvas| -> Vec<i32> { (0..57).filter(|y| a.row(*y) != b.row(*y)).collect() };
    let text = |c: &Canvas, y: i32| c.row(y).iter().map(|c| c.ch).collect::<String>();
    // The app with the most RAM is the first line, the first part of the bar and the first name.
    let (_, plain, in_list) = start(&[Key::Click(10, 29)]);
    let rows = changed(&plain, &in_list);
    for y in [7, 8, 9, 11, 29] {
        assert!(rows.contains(&y), "nothing is marked in line {y}: {}", text(&plain, y));
    }
    for (x, y) in [(3, 8), (5, 11)] {
        let (_, _, in_block) = start(&[Key::Click(x, y)]);
        assert_eq!(changed(&in_list, &in_block), [0; 0], "a click at {x},{y} marks something else");
    }
    // An app without a color of its own is taken out of the others.
    let name = |y: i32| {
        let line: String = text(&plain, y).chars().skip(4).take(20).collect();
        line.split("  ").next().unwrap().trim().to_string()
    };
    let names = |c: &Canvas| (11..14).map(|y| text(c, y).chars().take(110).collect::<String>()).collect::<String>();
    let small = (30..48).find(|y| text(&plain, *y).chars().nth(2) == Some('●') && !names(&plain).contains(&name(*y)));
    let Some(y) = small else { return };
    println!("without a color: {}", name(y));
    let (mut ui, plain, c) = start(&[Key::Click(10, y)]);
    assert!(names(&c).contains(&name(y)), "{} is missing in {}", name(y), names(&c));
    ui.key(Key::Esc, Some(&v));
    assert_eq!(changed(&plain, &ui.draw(Some(&v), None, 223, 57)), [0; 0]);
}

#[test]
fn buttons_and_titles_can_be_clicked() {
    let v = view();
    let mut ui = ui();
    let mut press = |what: &str| {
        let (x, y) = place(&ui.draw(Some(&v), None, 223, 57), what, 27);
        let action = ui.key(Key::Click(x + 1, y), Some(&v));
        (action, lines(&ui.draw(Some(&v), None, 223, 57)).iter().map(|l| l.iter().collect::<String>()).collect::<Vec<_>>())
    };
    let has = |lines: &[String], what: &str| lines.iter().any(|l| l.contains(what));
    assert!(has(&press(" Tab ").1, " All processes "));
    assert!(has(&press(" Tab ").1, " Apps "));
    assert!(has(&press(" d ").1, " Disks and who uses them "));
    assert!(has(&press(" Esc ").1, " Apps "));
    assert!(has(&press("swap").1, "swap ▼"));
    assert!(has(&press("CPU  ").1, "CPU ▼"));
    assert!(has(&press(" / ").1, "keep the search"));
    assert!(!has(&press(" Esc ").1, "keep the search"));
    assert!(has(&press(" ? ").1, " Help "));
    // The help covers the rest, so a click anywhere only closes it.
    assert!(!has(&press("Unmark, or go back").1, " Help "));
    let (action, lines) = press(" r ");
    assert_eq!(action, Action::Refresh);
    assert!(has(&lines, "live   every 2 s"));
    assert_eq!(press(" Space ").0, Action::Freeze);
    assert_eq!(press(" q ").0, Action::Quit);
}

#[test]
fn blocks_can_be_hidden_and_shown() {
    let v = view();
    let mut ui = ui();
    let titles = [" 1 Memory ", " 2 CPU ", " 3 GPU ", " 4 Temp", " 5 Disks ", " 6 Network "];
    let shown = |ui: &mut Ui, w: i32, h: i32| {
        let lines = lines(&ui.draw(Some(&v), None, w, h));
        let text: Vec<String> = lines.iter().map(|l| l.iter().collect()).collect();
        titles.iter().enumerate().filter(|(_, t)| text.iter().any(|l| l.contains(*t))).map(|(i, _)| i + 1).collect::<Vec<_>>()
    };
    let with = |blocks: &[usize]| blocks.iter().copied().filter(|b| *b != 3 || !v.frame.gpus.is_empty()).collect::<Vec<_>>();
    // The network is hidden at first.
    assert_eq!(shown(&mut ui, 223, 57), with(&[1, 2, 3, 4, 5]));
    ui.key(Key::Char('6'), Some(&v));
    assert_eq!(shown(&mut ui, 223, 57), with(&[1, 2, 3, 4, 5, 6]));
    check_sums(&ui.draw(Some(&v), None, 223, 57), " Apps ");
    // Too narrow for all of them, which has to be said.
    if !v.frame.gpus.is_empty() {
        assert_eq!(shown(&mut ui, 120, 35), [1, 2, 3, 4, 5]);
        place(&ui.draw(Some(&v), None, 120, 35), "no room for 6 network", 34);
    }
    // The number in the title and the one at the bottom do the same.
    for from in [0, 56] {
        let c = ui.draw(Some(&v), None, 223, 57);
        let (x, y) = if from == 0 { place(&c, " 5 Disks ", 0) } else { place(&c, " 5 6  blocks", from) };
        ui.key(Key::Click(x + 1, y), Some(&v));
        assert_eq!(shown(&mut ui, 223, 57), if from == 0 { with(&[1, 2, 3, 4, 6]) } else { with(&[1, 2, 3, 4, 5, 6]) });
    }
    // The list gets the room of a whole row.
    for number in "3456".chars() {
        ui.key(Key::Char(number), Some(&v));
    }
    assert_eq!(shown(&mut ui, 223, 57), [1, 2]);
    assert_eq!(place(&ui.draw(Some(&v), None, 223, 57), " Apps ", 0).1, 15);
    ui.key(Key::Char('1'), Some(&v));
    ui.key(Key::Char('2'), Some(&v));
    assert_eq!(place(&ui.draw(Some(&v), None, 223, 57), " Apps ", 0).1, 1);
    // From the whole page a number leads back to its block.
    ui.key(Key::Char('f'), Some(&v));
    ui.key(Key::Char('2'), Some(&v));
    assert_eq!(shown(&mut ui, 223, 57), [2]);
}

#[test]
fn two_clicks_on_the_title_give_the_list_the_whole_page() {
    let v = view();
    let mut ui = ui();
    let has = |c: &Canvas, what: &str| lines(c).iter().any(|l| l.iter().collect::<String>().contains(what));
    for (key, title) in
        [(Key::Down, " Apps "), (Key::Tab, " All processes "), (Key::Enter, " Processes "), (Key::Char('d'), " Disks and who ")]
    {
        ui.key(key, Some(&v));
        let before = ui.draw(Some(&v), None, 223, 57);
        let twice = |ui: &mut Ui| {
            let (x, y) = place(&ui.draw(Some(&v), None, 223, 57), title, 0);
            for _ in 0..2 {
                ui.key(Key::Click(x + 2, y), Some(&v));
                ui.draw(Some(&v), None, 223, 57);
            }
            ui.draw(Some(&v), None, 223, 57)
        };
        let whole = twice(&mut ui);
        assert!(!has(&whole, " Memory ") && has(&whole, title), "{title}");
        let after = twice(&mut ui);
        assert!((0..57).all(|y| after.row(y) == before.row(y)), "{title}: something else has changed");
    }
    // Esc goes back one step at a time: the selection, then the size.
    let mut ui = self::ui();
    for key in [Key::Char('f'), Key::Down] {
        ui.key(key, Some(&v));
        ui.draw(Some(&v), None, 223, 57);
    }
    ui.key(Key::Esc, Some(&v));
    assert!(!has(&ui.draw(Some(&v), None, 223, 57), " Memory "));
    ui.key(Key::Esc, Some(&v));
    assert!(has(&ui.draw(Some(&v), None, 223, 57), " Memory "));
}
