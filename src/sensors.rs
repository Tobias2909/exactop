//! Temperatures and fans from the kernel's hwmon drivers.
use crate::Paths;
use crate::parse;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Some sensors sit behind a slow bus or make a drive answer a command, which takes
/// milliseconds and could keep an idle drive awake. Those are read less often.
#[derive(Default)]
pub struct Gauges {
    slow: HashMap<PathBuf, (Instant, Option<i64>)>,
}

impl Gauges {
    const SLOW: Duration = Duration::from_micros(500);
    /// A little under 5 s, so that every fifth look at 1 s intervals reads again.
    const PAUSE: Duration = Duration::from_millis(4500);

    pub fn read(&mut self, path: &Path) -> Option<i64> {
        if let Some((_, value)) = self.slow.get(path).filter(|(at, _)| at.elapsed() < Self::PAUSE) {
            return *value;
        }
        let start = Instant::now();
        let value = parse::read(path).and_then(|v| v.trim().parse().ok());
        if start.elapsed() > Self::SLOW {
            self.slow.insert(path.to_path_buf(), (Instant::now(), value));
        } else {
            self.slow.remove(path);
        }
        value
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Temperature {
    /// Stable name for settings, such as `k10temp/temp1`.
    pub id: String,
    pub name: String,
    pub celsius: f32,
    /// The limit given by the driver, if it is a sensible one.
    pub limit: Option<f32>,
    /// False for sensors the driver gives no usable name for.
    pub known: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Fan {
    pub id: String,
    pub name: String,
    pub rpm: u32,
}

pub fn read(paths: &Paths, gauges: &mut Gauges) -> (Vec<Temperature>, Vec<Fan>) {
    let (mut temps, mut fans) = (Vec::new(), Vec::new());
    let mut chips: Vec<_> =
        fs::read_dir(paths.sys.join("class/hwmon")).into_iter().flatten().flatten().map(|e| e.path()).collect();
    // The hwmon numbers change between boots, the device paths do not.
    chips.sort_by_key(|p| fs::canonicalize(p).unwrap_or_default());
    let mut memory = 0;
    for dir in chips {
        let Some(chip) = parse::read_trim(dir.join("name")) else { continue };
        // Disks show their own temperature.
        if chip == "nvme" || chip == "drivetemp" {
            continue;
        }
        if chip == "spd5118" || chip == "jc42" {
            memory += 1;
        }
        let mut inputs: Vec<(u32, bool)> = fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let file = e.file_name().to_string_lossy().into_owned();
                let stem = file.strip_suffix("_input")?;
                let fan = stem.strip_prefix("fan").and_then(|n| n.parse().ok()).map(|n| (n, true));
                fan.or_else(|| Some((stem.strip_prefix("temp")?.parse().ok()?, false)))
            })
            .collect();
        inputs.sort();
        for (number, is_fan) in inputs {
            let stem = format!("{}{number}", if is_fan { "fan" } else { "temp" });
            // The graphics card brings its own fan and main temperature.
            if chip == "amdgpu" && number == 1 {
                continue;
            }
            let Some(raw) = gauges.read(&dir.join(format!("{stem}_input"))) else { continue };
            let label = parse::read_trim(dir.join(format!("{stem}_label")));
            let id = format!("{chip}/{stem}");
            if is_fan {
                let name = label.unwrap_or_else(|| format!("Fan {number}"));
                fans.push(Fan { id, name, rpm: raw.max(0) as u32 });
                continue;
            }
            let celsius = raw as f32 / 1000.0;
            // Unconnected sensors report nonsense such as -128 or 255 degrees.
            if !(-40.0..150.0).contains(&celsius) || celsius == 0.0 {
                continue;
            }
            let limit = ["crit", "max"]
                .iter()
                .filter_map(|k| Some(parse::read_u64(dir.join(format!("{stem}_{k}")))? as f32 / 1000.0))
                .find(|l| (40.0..=130.0).contains(l));
            let known = friendly(&chip, label.as_deref(), memory);
            let name = known.clone().unwrap_or_else(|| format!("{chip} {}", label.unwrap_or(stem)));
            temps.push(Temperature { id, name, celsius, limit, known: known.is_some() });
        }
    }
    (temps, fans)
}

fn friendly(chip: &str, label: Option<&str>, memory: u32) -> Option<String> {
    Some(match (chip, label) {
        ("k10temp" | "zenpower", Some("Tctl")) => "CPU".into(),
        ("k10temp" | "zenpower", Some("Tdie")) => "CPU die".into(),
        ("k10temp" | "zenpower", Some(l)) if l.starts_with("Tccd") => match &l[4..] {
            "1" => "CPU die".into(),
            n => format!("CPU die {n}"),
        },
        ("coretemp", Some(l)) if l.starts_with("Package") => "CPU".into(),
        ("coretemp", Some(l)) => l.into(),
        ("amdgpu", Some("junction")) => "GPU hot".into(),
        ("amdgpu", Some(l)) => format!("GPU {l}"),
        ("spd5118" | "jc42", _) => format!("RAM {memory}"),
        (c, _) if c.starts_with("prom") && c.ends_with("xhci") => "Chipset".into(),
        (c, _) if c.contains("phy") || c.starts_with("iwlwifi") => "WLAN".into(),
        (c, _) if c.starts_with("r8169") || c.starts_with("igc") || c.starts_with("enp") => "LAN".into(),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_chips_get_plain_names() {
        assert_eq!(friendly("k10temp", Some("Tctl"), 0).as_deref(), Some("CPU"));
        assert_eq!(friendly("k10temp", Some("Tccd2"), 0).as_deref(), Some("CPU die 2"));
        assert_eq!(friendly("spd5118", None, 2).as_deref(), Some("RAM 2"));
        assert_eq!(friendly("mt7921_phy0", None, 0).as_deref(), Some("WLAN"));
        assert_eq!(friendly("nct6687", Some("Thermistor 0"), 0), None);
    }
}
