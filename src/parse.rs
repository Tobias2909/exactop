//! Text formats of the kernel's files. Pure functions, no file access.
use std::cell::RefCell;
use std::fs::File;
use std::io::{ErrorKind, Read};
use std::path::Path;

/// Kernel files report a size of zero, for which the standard library reads in many small
/// steps. One large buffer needs a single step, which matters with hundreds of files.
pub fn read(path: impl AsRef<Path>) -> Option<String> {
    thread_local!(static BUFFER: RefCell<Vec<u8>> = RefCell::new(vec![0; 1 << 16]));
    let mut file = File::open(path).ok()?;
    BUFFER.with_borrow_mut(|buffer| {
        let mut len = 0;
        loop {
            if len == buffer.len() {
                buffer.resize(len * 2, 0);
            }
            match file.read(&mut buffer[len..]) {
                Ok(0) => return Some(String::from_utf8_lossy(&buffer[..len]).into_owned()),
                Ok(n) => len += n,
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(_) => return None,
            }
        }
    })
}

pub fn read_u64(path: impl AsRef<Path>) -> Option<u64> {
    read(path)?.trim().parse().ok()
}

pub fn read_trim(path: impl AsRef<Path>) -> Option<String> {
    let text = read(path)?;
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// Lines like `MemTotal:  123 kB` (returned in bytes) or `anon 123`.
pub fn pairs(text: &str) -> impl Iterator<Item = (&str, u64)> {
    text.lines().filter_map(|line| {
        let mut words = line.split_ascii_whitespace();
        let key = words.next()?.trim_end_matches(':');
        let value: u64 = words.next()?.parse().ok()?;
        Some((key, if words.next() == Some("kB") { value * 1024 } else { value }))
    })
}

pub fn value(text: &str, key: &str) -> Option<u64> {
    pairs(text).find(|(k, _)| *k == key).map(|(_, v)| v)
}

/// Several values in the order they stand in the text, which is read only once.
pub fn values<const N: usize>(text: &str, keys: [&str; N]) -> [Option<u64>; N] {
    let mut found = [None; N];
    let mut at = 0;
    for line in text.lines() {
        let Some(rest) = keys.get(at).and_then(|key| line.strip_prefix(key)) else { continue };
        if let Some(number) = rest.strip_prefix(':').and_then(|r| r.split_whitespace().next()) {
            found[at] = number.parse().ok().map(|v: u64| if rest.ends_with(" kB") { v * 1024 } else { v });
            at += 1;
        }
    }
    found
}

/// Major and minor number of a block device.
pub type Dev = (u32, u32);

pub fn dev(text: &str) -> Option<Dev> {
    let (major, minor) = text.trim().split_once(':')?;
    Some((major.parse().ok()?, minor.parse().ok()?))
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Bytes {
    pub read: u64,
    pub write: u64,
}

/// A cgroup's `io.stat`: bytes per block device.
pub fn io_stat(text: &str) -> Vec<(Dev, Bytes)> {
    text.lines()
        .filter_map(|line| {
            let mut words = line.split_ascii_whitespace();
            let dev = dev(words.next()?)?;
            let mut bytes = Bytes::default();
            for word in words {
                match word.split_once('=') {
                    Some(("rbytes", v)) => bytes.read = v.parse().ok()?,
                    Some(("wbytes", v)) => bytes.write = v.parse().ok()?,
                    _ => {}
                }
            }
            Some((dev, bytes))
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct PidStat {
    pub name: String,
    pub parent: i32,
    /// Clock ticks of user and system time.
    pub ticks: u64,
    pub threads: u32,
    /// Start time in ticks since boot. With the pid it identifies a process for good.
    pub start: u64,
}

/// `/proc/PID/stat`. The name may itself contain spaces and brackets.
pub fn pid_stat(text: &str) -> Option<PidStat> {
    let open = text.find('(')?;
    let close = text.rfind(')')?;
    let rest: Vec<&str> = text.get(close + 1..)?.split_ascii_whitespace().collect();
    let number = |i: usize| rest.get(i)?.parse::<u64>().ok();
    Some(PidStat {
        name: text.get(open + 1..close)?.to_string(),
        parent: rest.get(1)?.parse().ok()?,
        ticks: number(11)? + number(12)?,
        threads: number(17)? as u32,
        start: number(19)?,
    })
}

/// systemd writes special characters in unit names as `\x2d`.
pub fn unescape(name: &str) -> String {
    let mut out = Vec::with_capacity(name.len());
    let bytes = name.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let code = bytes.get(i..i + 4).filter(|b| b.starts_with(b"\\x"));
        match code.and_then(|b| std::str::from_utf8(&b[2..]).ok()).and_then(|h| u8::from_str_radix(h, 16).ok()) {
            Some(byte) => {
                out.push(byte);
                i += 4;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units_are_converted_to_bytes() {
        let text = "MemTotal:       32768000 kB\nHugePages_Total:       0\nanon 4096\n";
        assert_eq!(value(text, "MemTotal"), Some(32768000 * 1024));
        assert_eq!(value(text, "anon"), Some(4096));
        assert_eq!(value(text, "missing"), None);
    }

    #[test]
    fn io_stat_ignores_unknown_fields() {
        let text = "8:48 rbytes=10 wbytes=20 rios=1 wios=2 dbytes=0 dios=0\n253:0 rbytes=1 wbytes=2\n";
        assert_eq!(io_stat(text), vec![((8, 48), Bytes { read: 10, write: 20 }), ((253, 0), Bytes { read: 1, write: 2 })]);
        assert!(io_stat("").is_empty());
    }

    #[test]
    fn process_names_may_contain_brackets_and_spaces() {
        let text = "42 (a) b (c)) S 7 1 1 0 -1 4194304 1 0 0 0 30 12 0 0 20 0 5 0 9000 1 1";
        let stat = pid_stat(text).unwrap();
        assert_eq!(stat, PidStat { name: "a) b (c)".into(), parent: 7, ticks: 42, threads: 5, start: 9000 });
        assert!(pid_stat("garbage").is_none());
    }

    #[test]
    fn unit_names_are_unescaped() {
        assert_eq!(unescape(r"app-proton\x2dmail@1.service"), "app-proton-mail@1.service");
        assert_eq!(unescape(r"broken\x2"), r"broken\x2");
        assert_eq!(unescape(r"a\xzzb"), r"a\xzzb");
    }
}
