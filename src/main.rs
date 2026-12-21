use exactop::canvas::Canvas;
use exactop::collect::{Collector, Update, Wanted};
use exactop::config::Config;
use exactop::history::History;
use exactop::term::Terminal;
use exactop::ui::{Action, Ui, View};
use exactop::{Paths, print};
use std::io::{Write, stdout};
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
        ["--themes"] => {
            println!("{}", Ui::new(Config::load(), None).theme_names().join("\n"));
            return ExitCode::SUCCESS;
        }
        ["--print"] => {
            print::once(Paths::default());
            return ExitCode::SUCCESS;
        }
        ["--version" | "-V"] => {
            println!("exactop {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        ["--help" | "-h"] => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    }
    match run(theme) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("exactop: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(theme: Option<&str>) -> std::io::Result<()> {
    let mut ui = Ui::new(Config::load(), theme);
    let terminal = Terminal::open()?;
    let collector = Collector::start(Paths::default())?;
    let true_color = std::env::var("COLORTERM").is_ok_and(|v| v == "truecolor" || v == "24bit");
    let mut history = History::default();
    let mut live: Option<View> = None;
    let mut frozen: Option<(View, Instant)> = None;
    let mut wanted = Wanted::Nothing;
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
                Action::Freeze => frozen = if frozen.is_some() { None } else { live.clone().map(|v| (v, Instant::now())) },
            }
        }
        if ui.wanted() != wanted {
            wanted = ui.wanted();
            collector.want(wanted.clone());
        }
        for update in collector.updates() {
            new = true;
            match update {
                Update::Frame(frame, places) => {
                    history.add(&frame);
                    let processes = live.take().and_then(|v| v.processes);
                    live = Some(View { frame: *frame, history: history.clone(), processes, places, taken: Instant::now() });
                }
                Update::Processes(of, list) => {
                    if let Some(view) = &mut live {
                        view.processes = Some((of, list));
                    }
                }
            }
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
