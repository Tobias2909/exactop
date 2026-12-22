//! Single processes.
use crate::parse::{self, Bytes, PidStat};
use crate::{Paths, Timed};

#[derive(Clone, Debug)]
pub struct Process {
    pub pid: i32,
    pub stat: Timed<PidStat>,
    /// Memory that belongs to this process, without anything shared.
    pub used: u64,
    /// Mapped file contents, which are cache. Files used by several processes count in each.
    pub cached: u64,
    pub swap: u64,
    /// Only for processes of the same user.
    pub io: Option<Timed<Bytes>>,
    /// What people call the program: no folders, no arguments.
    pub program: String,
    pub arguments: String,
}

pub fn stat(paths: &Paths, pid: i32) -> Option<PidStat> {
    parse::pid_stat(&parse::read(paths.proc.join(format!("{pid}/stat")))?)
}

/// `command` gives the program and its arguments if they are known already. Asking for them
/// takes as long as for the load.
pub fn read(paths: &Paths, pid: i32, command: impl FnOnce(&PidStat) -> Option<(String, String)>) -> Option<Process> {
    let dir = paths.proc.join(pid.to_string());
    let stat = Timed::now(stat(paths, pid)?);
    let status = parse::read(dir.join("status"))?;
    let [used, cached, swap] = parse::values(&status, ["RssAnon", "RssFile", "VmSwap"]).map(|v| v.unwrap_or(0));
    let io = parse::read(dir.join("io")).and_then(|text| {
        Some(Timed::now(Bytes { read: parse::value(&text, "read_bytes")?, write: parse::value(&text, "write_bytes")? }))
    });
    let (program, arguments) =
        command(&stat.value).unwrap_or_else(|| split_command(&parse::read(dir.join("cmdline")).unwrap_or_default()));
    Some(Process {
        pid,
        used,
        cached,
        swap,
        io,
        program: if program.is_empty() { stat.value.name.clone() } else { program },
        arguments,
        stat,
    })
}

/// Splits `/proc/PID/cmdline`, where zeros separate the arguments.
fn split_command(text: &str) -> (String, String) {
    let (first, rest) = text.split_once('\0').unwrap_or((text, ""));
    // Browsers and others write everything into the first argument.
    let (path, more) = first.find(" -").map_or((first, ""), |at| first.split_at(at));
    // Windows programs in Wine have backslashes, login shells a dash in front.
    let program = path.trim().rsplit(['/', '\\']).next().unwrap_or(path).trim_start_matches('-');
    let arguments = format!("{more} {}", rest.replace('\0', " "));
    (program.to_string(), arguments.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::split_command;

    #[test]
    fn programs_have_short_names() {
        let cases = [
            ("/usr/bin/godot\0--path\0.\0", "godot", "--path ."),
            ("/opt/Discord/Discord --type=zygote --dir=/a/b", "Discord", "--type=zygote --dir=/a/b"),
            ("C:\\Program Files\\Game\\Game.exe\0-window\0", "Game.exe", "-window"),
            ("/home/me/My Games/run it\0", "run it", ""),
            ("-zsh\0", "zsh", ""),
            ("", "", ""),
        ];
        for (text, program, arguments) in cases {
            assert_eq!(split_command(text), (program.to_string(), arguments.to_string()), "{text}");
        }
    }
}
