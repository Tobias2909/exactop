//! Single processes. Only read for the app that is open, or for the flat list.
use crate::parse::{self, Bytes, PidStat};
use crate::{Paths, Timed};

#[derive(Clone, Debug)]
pub struct Process {
    pub pid: i32,
    pub stat: Timed<PidStat>,
    pub uid: u32,
    /// Memory that belongs to this process, without anything shared.
    pub used: u64,
    /// Mapped file contents, which are cache. Files used by several processes count in each.
    pub cached: u64,
    pub swap: u64,
    /// Only for processes of the same user.
    pub io: Option<Timed<Bytes>>,
    pub command: String,
}

pub fn stat(paths: &Paths, pid: i32) -> Option<PidStat> {
    parse::pid_stat(&parse::read(paths.proc.join(format!("{pid}/stat")))?)
}

pub fn read(paths: &Paths, pid: i32) -> Option<Process> {
    let dir = paths.proc.join(pid.to_string());
    let stat = Timed::now(stat(paths, pid)?);
    let status = parse::read(dir.join("status"))?;
    let get = |key| parse::value(&status, key).unwrap_or(0);
    let io = parse::read(dir.join("io")).and_then(|text| {
        Some(Timed::now(Bytes { read: parse::value(&text, "read_bytes")?, write: parse::value(&text, "write_bytes")? }))
    });
    let command = parse::read(dir.join("cmdline")).unwrap_or_default().replace('\0', " ").trim().to_string();
    Some(Process {
        pid,
        uid: get("Uid") as u32,
        used: get("RssAnon"),
        cached: get("RssFile"),
        swap: get("VmSwap"),
        io,
        command: if command.is_empty() { stat.value.name.clone() } else { command },
        stat,
    })
}
