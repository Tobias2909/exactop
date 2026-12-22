use exactop::canvas::Canvas;
use exactop::collect::Collector;
use exactop::config::Config;
use exactop::history::History;
use exactop::term::Terminal;
use exactop::ui::{Action, Ui, View};
use exactop::{Paths, print};
use std::io::{ErrorKind, Write, stdout};
use std::process::ExitCode;
use std::time::Instant;

const USAGE: &str = "exactop shows what your computer is doing, with numbers that add up.

  exactop                 start, press ? for help
  exactop --theme NAME    start with this theme
  exactop --themes        list all themes
  exactop --print         print the numbers once as plain text
  exactop --version";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let mut theme = None;
    match words[..] {
        [] => {}
        ["--theme", name] => theme = Some(name),
        ["--themes"] => return printed(writeln!(stdout(), "{}", Ui::new(Config::load(), None).theme_names().join("\n"))),
        ["--print"] => return printed(print::once(Paths::default(), &mut stdout().lock())),
        ["--version" | "-V"] => return printed(writeln!(stdout(), "exactop {}", env!("CARGO_PKG_VERSION"))),
        ["--help" | "-h"] => return printed(writeln!(stdout(), "{USAGE}")),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    }
    ended(run(theme))
}

fn ended(result: std::io::Result<()>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("exactop: {e}");
            ExitCode::FAILURE
        }
    }
}

/// A reader that has seen enough is no error, such as in `exactop --print | head`.
fn printed(result: std::io::Result<()>) -> ExitCode {
    ended(result.or_else(|e| if e.kind() == ErrorKind::BrokenPipe { Ok(()) } else { Err(e) }))
}

fn run(theme: Option<&str>) -> std::io::Result<()> {
    let mut ui = Ui::new(Config::load(), theme);
    let terminal = Terminal::open()?;
    let collector = Collector::start(Paths::default(), ui.every())?;
    let true_color = std::env::var("COLORTERM").is_ok_and(|v| v == "truecolor" || v == "24bit");
    let mut history = History::default();
    let mut live: Option<View> = None;
    let mut frozen: Option<(View, Instant)> = None;
    let mut shown: Option<Canvas> = None;
    let mut drawn = Instant::now();
    loop {
        let keys = terminal.wait(collector.fd(), 250);
        if terminal.ended() {
            return Ok(());
        }
        let mut new = !keys.is_empty();
        for key in keys {
            let view = frozen.as_ref().map(|f| &f.0).or(live.as_ref());
            match ui.key(key, view) {
                Action::Nothing => {}
                Action::Quit => return Ok(()),
                Action::Refresh => collector.set_refresh(ui.every()),
                Action::Freeze => frozen = if frozen.is_some() { None } else { live.clone().map(|v| (v, Instant::now())) },
            }
        }
        for update in collector.updates() {
            new = true;
            history.add(&update.frame, update.every);
            live = Some(View::new(update, history.clone()));
        }
        let size = terminal.size();
        let resized = shown.as_ref().is_none_or(|s| (s.w, s.h) != size);
        // Once a second even without news, so that a standstill gets noticed.
        if new || resized || drawn.elapsed().as_millis() >= 1000 {
            let view = frozen.as_ref().map(|f| &f.0).or(live.as_ref());
            let canvas = ui.draw(view, frozen.as_ref().map(|f| f.1.elapsed()), size.0, size.1);
            let mut out = stdout().lock();
            out.write_all(canvas.changes(shown.as_ref(), true_color).as_bytes())?;
            out.flush()?;
            shown = Some(canvas);
            drawn = Instant::now();
        }
    }
}
