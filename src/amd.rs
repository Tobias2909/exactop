//! AMD graphics cards through the files of the amdgpu driver. For every program it counts
//! how long it kept the card busy and how much video memory it has.
use crate::gpu::Gpu;
use crate::{Paths, Timed, parse};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::time::{Duration, Instant};

struct Card {
    device: PathBuf,
    hwmon: Option<PathBuf>,
    /// The PCI address, which the driver also gives for every program.
    slot: String,
    name: String,
}

/// What the driver says about one open connection of a program to a card.
#[derive(Debug, PartialEq)]
struct Client {
    slot: String,
    id: u64,
    vram: u64,
    /// Nanoseconds of drawing and computing.
    busy: u64,
}

fn client(fdinfo: &str) -> Option<Client> {
    let fields: Vec<(&str, &str)> =
        fdinfo.lines().filter_map(|l| l.split_once(':')).map(|(key, value)| (key.trim(), value.trim())).collect();
    let get = |key: &str| fields.iter().find(|(k, _)| *k == key).map(|(_, v)| *v);
    if get("drm-driver")? != "amdgpu" {
        return None;
    }
    let bytes = |value: &str| {
        let (number, unit) = value.split_once(' ').unwrap_or((value, ""));
        let factor = match unit.trim() {
            "KiB" => 1 << 10,
            "MiB" => 1 << 20,
            _ => 1,
        };
        Some(number.parse::<u64>().ok()? * factor)
    };
    // The driver leaves out what was never used.
    let busy = |engine: &str| get(engine).and_then(|v| v.split(' ').next()?.parse::<u64>().ok()).unwrap_or(0);
    Some(Client {
        slot: get("drm-pdev")?.to_string(),
        id: get("drm-client-id")?.parse().ok()?,
        vram: get("drm-resident-vram").or(get("drm-memory-vram")).and_then(bytes).unwrap_or(0),
        // The load of the card also covers these two.
        busy: busy("drm-engine-gfx") + busy("drm-engine-compute"),
    })
}

/// Looking through the open files of all programs takes a while, so this only happens now
/// and then. New programs and those that use a card are looked at every time.
const SEARCH: Duration = Duration::from_millis(4500);

pub struct Amd {
    cards: Vec<Card>,
    /// The busy time of each connection at the last look.
    busy: HashMap<(usize, u64), Timed<u64>>,
    users: HashSet<i32>,
    known: HashSet<i32>,
    /// Programs whose open files only root can see, such as `kwin_wayland`.
    hidden: HashSet<i32>,
    searched: Option<Instant>,
}

impl Amd {
    pub fn find(paths: &Paths) -> Option<Amd> {
        let mut cards: Vec<Card> = fs::read_dir(paths.sys.join("class/drm"))
            .ok()?
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().strip_prefix("card").is_some_and(|n| n.parse::<u32>().is_ok()))
            .filter_map(|e| {
                let device = fs::canonicalize(e.path().join("device")).ok()?;
                // Only this driver has the file.
                parse::read_u64(device.join("mem_info_vram_total"))?;
                Some(Card {
                    hwmon: fs::read_dir(device.join("hwmon")).ok().and_then(|mut d| Some(d.next()?.ok()?.path())),
                    slot: device.file_name()?.to_string_lossy().into_owned(),
                    name: name(&device).unwrap_or("AMD graphics card".into()),
                    device,
                })
            })
            .collect();
        cards.sort_by(|a, b| a.slot.cmp(&b.slot));
        (!cards.is_empty()).then(|| Amd {
            cards,
            busy: HashMap::new(),
            users: HashSet::new(),
            known: HashSet::new(),
            hidden: HashSet::new(),
            searched: None,
        })
    }

    pub fn read(&mut self, paths: &Paths, pids: &[i32]) -> Vec<Gpu> {
        let mut gpus: Vec<Gpu> = self.cards.iter().map(card).collect();
        let search = self.searched.is_none_or(|at| at.elapsed() > SEARCH);
        if search {
            self.searched = Some(Instant::now());
            // Numbers of ended programs are used again.
            self.known.clear();
            self.users.clear();
            self.hidden.clear();
        }
        let mut pids: Vec<i32> =
            pids.iter().copied().filter(|p| search || self.users.contains(p) || !self.known.contains(p)).collect();
        // A connection can be shared by several programs. It counts for the oldest one.
        pids.sort_unstable();
        let mut busy = HashMap::new();
        for pid in pids {
            self.known.insert(pid);
            self.users.remove(&pid);
            let Some(clients) = clients(paths, pid) else {
                self.hidden.insert(pid);
                continue;
            };
            for (at, client) in clients {
                self.users.insert(pid);
                let Some(i) = self.cards.iter().position(|c| c.slot == client.slot) else { continue };
                let old = self.busy.get(&(i, client.id));
                let value = client.busy.max(old.map_or(0, |o| o.value));
                if busy.insert((i, client.id), Timed { at, value }).is_some() {
                    continue;
                }
                *gpus[i].vram_by_pid.entry(pid).or_default() += client.vram;
                if let Some(old) = old {
                    let time = (at - old.at).as_nanos().max(1) as f64;
                    let load = gpus[i].percent_by_pid.entry(pid).or_default();
                    *load = (*load + 100.0 * (value - old.value) as f64 / time).min(100.0);
                }
            }
        }
        self.busy = busy;
        for gpu in &mut gpus {
            gpu.hidden.clone_from(&self.hidden);
        }
        gpus
    }
}

/// `None` if only root can see what the program has open.
fn clients(paths: &Paths, pid: i32) -> Option<Vec<(Instant, Client)>> {
    let dir = paths.proc.join(pid.to_string());
    let files = match fs::read_dir(dir.join("fd")) {
        Err(e) if e.kind() == ErrorKind::PermissionDenied => return None,
        files => files.into_iter().flatten().flatten(),
    };
    let found = files
        .filter(|f| fs::read_link(f.path()).is_ok_and(|to| to.starts_with("/dev/dri")))
        .filter_map(|f| {
            let at = Instant::now();
            Some((at, client(&parse::read(dir.join("fdinfo").join(f.file_name()))?)?))
        })
        .collect();
    Some(found)
}

fn card(card: &Card) -> Gpu {
    // Only graphics inside a processor have this voltage.
    let inside = card.hwmon.as_ref().is_some_and(|h| h.join("in1_input").exists());
    let mut gpu = Gpu { name: card.name.clone(), inside, ..Gpu::default() };
    let file = |name: &str| parse::read_u64(card.device.join(name));
    gpu.vram_total = file("mem_info_vram_total");
    // A card that switched itself off stays off.
    if parse::read_trim(card.device.join("power/runtime_status")).as_deref() == Some("suspended") {
        return gpu;
    }
    gpu.percent = file("gpu_busy_percent").map(|p| p.min(100) as u32);
    gpu.vram_used = file("mem_info_vram_used");
    if let Some(hwmon) = &card.hwmon {
        let sensor = |name: &str| parse::read_u64(hwmon.join(name));
        gpu.celsius = sensor("temp1_input").map(|t| (t as f64 / 1000.0).round() as u32);
        gpu.watts = sensor("power1_average").or(sensor("power1_input")).map(|w| w as f32 / 1e6);
        gpu.fans = sensor("fan1_input").map(|rpm| rpm as u32).into_iter().collect();
    }
    gpu
}

/// The name from the list that comes with every AMD driver.
fn name(device: &std::path::Path) -> Option<String> {
    let id = |file: &str| Some(parse::read_trim(device.join(file))?.trim_start_matches("0x").to_uppercase());
    let (model, revision) = (id("device")?, id("revision")?);
    let list = parse::read("/usr/share/libdrm/amdgpu.ids")?;
    list.lines().find_map(|line| {
        let mut parts = line.splitn(3, ',').map(str::trim);
        let same = parts.next()? == model && parts.next()? == revision;
        same.then(|| parts.next().map(str::to_string))?
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_formats_of_the_driver_are_understood() {
        // Up to Linux 6.1 or so, with the driver's odd spaces, and the newer one.
        let old = "pos:\t0\nflags:\t02100002\npasid:\t32771\ndrm-driver:\tamdgpu\ndrm-pdev:\t0000:03:00.0\n\
                   drm-client-id:\t42\ndrm-memory-vram:\t2048 KiB\ndrm-memory-gtt: \t512 KiB\ndrm-memory-cpu: \t0 KiB\n\
                   drm-engine-gfx:\t1500 ns\ndrm-engine-compute:\t500 ns\ndrm-engine-dec:\t9000 ns\n";
        let new = "drm-driver:\tamdgpu\ndrm-client-id:\t42\ndrm-pdev:\t0000:03:00.0\ndrm-total-vram:\t9 MiB\n\
                   drm-shared-vram:\t0\ndrm-resident-vram:\t2 MiB\ndrm-memory-vram:\t2048 KiB\ndrm-engine-gfx:\t2000 ns\n";
        let expected = Client { slot: "0000:03:00.0".into(), id: 42, vram: 2 << 20, busy: 2000 };
        assert_eq!(client(old), Some(expected));
        assert_eq!(client(new), client(old));
        assert_eq!(client(&new.replace("amdgpu", "i915")), None);
        assert_eq!(client("pos:\t0\nflags:\t0100002\n"), None);
    }
}
