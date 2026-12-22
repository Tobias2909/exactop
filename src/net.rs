//! Network connections: what came in and went out, as the kernel counts it.
use crate::parse::{self, Bytes};
use crate::{Paths, Timed};
use std::fs;

#[derive(Clone, Debug)]
pub struct Connection {
    /// Such as "enp5s0".
    pub id: String,
    pub name: String,
    pub mbit: Option<u32>,
    /// `read` is what came in, `write` what went out.
    pub bytes: Option<Timed<Bytes>>,
}

/// All real connections in use. Tunnels, bridges and containers would count the same traffic
/// twice, because it also goes through one of these.
pub fn read(paths: &Paths) -> Vec<Connection> {
    let entries = fs::read_dir(paths.sys.join("class/net")).into_iter().flatten().flatten();
    let mut all: Vec<_> = entries
        .filter(|e| e.path().join("device").exists())
        .map(|e| {
            let about = parse::read(e.path().join("uevent")).unwrap_or_default();
            let kind = match about.lines().find_map(|l| l.strip_prefix("DEVTYPE=")) {
                Some("wlan") => "WLAN",
                Some("wwan") => "Mobile",
                Some("bluetooth") => "Bluetooth",
                _ => "LAN",
            };
            (e.file_name().to_string_lossy().into_owned(), kind, e.path())
        })
        .collect();
    all.sort();
    // Counted before the unused ones go, so that a name never moves to another connection.
    let name = |i: usize| {
        let same = |end: usize| all[..end].iter().filter(|o| o.1 == all[i].1).count();
        if same(all.len()) > 1 { format!("{} {}", all[i].1, same(i) + 1) } else { all[i].1.to_string() }
    };
    let used = all.iter().enumerate().filter(|(_, (.., dir))| parse::read_u64(dir.join("carrier")) == Some(1));
    used.map(|(i, (id, _, dir))| {
        let count = |file: &str| parse::read_u64(dir.join("statistics").join(file));
        let bytes = count("rx_bytes").zip(count("tx_bytes")).map(|(read, write)| Timed::now(Bytes { read, write }));
        // Wireless ones do not say it here, others say 0 or -1 if they do not know.
        let mbit = parse::read_u64(dir.join("speed")).and_then(|v| u32::try_from(v).ok()).filter(|v| (1..u32::MAX).contains(v));
        Connection { id: id.clone(), name: name(i), mbit, bytes }
    })
    .collect()
}
