//! `~/.config/exactop/config`: the theme, the refresh, hidden blocks and own names for fans,
//! sensors, disks and connections.
//!
//! ```text
//! theme = Classic Color
//! refresh = 1
//! hidden = network, disks
//! name.nct6687/fan1 = Front top
//! name.nvme0n1 = Games
//! ```
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;
use std::{env, fs, io};

/// What can be chosen with a key. The file takes everything between the first and the longest.
const REFRESH: [f64; 5] = [0.5, 1.0, 2.0, 5.0, 10.0];
const LONGEST: f64 = 60.0;

/// The blocks above the list. The number of each one is its key.
pub const BLOCKS: [&str; 6] = ["memory", "cpu", "gpu", "temperatures", "disks", "network"];
pub const NETWORK: usize = 5;

#[derive(Clone, Debug, Default)]
pub struct Config {
    folder: Option<PathBuf>,
    pub theme: Option<String>,
    refresh: Option<f64>,
    /// `None` as long as nothing was chosen.
    hidden: Option<Vec<usize>>,
    pub names: HashMap<String, String>,
}

impl Config {
    pub fn load() -> Config {
        let home = || env::var_os("HOME").map(|h| PathBuf::from(h).join(".config"));
        let folder = env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).or_else(home);
        Config::from(folder.map(|f| f.join("exactop")))
    }

    pub fn from(folder: Option<PathBuf>) -> Config {
        let text = folder.as_ref().and_then(|f| fs::read_to_string(f.join("config")).ok()).unwrap_or_default();
        let mut config = Config { folder, ..Config::default() };
        for (key, value) in text.lines().filter(|l| !l.trim_start().starts_with('#')).filter_map(|l| l.split_once('=')) {
            match (key.trim(), value.trim()) {
                ("theme", name) => config.theme = Some(name.to_string()),
                ("refresh", time) => {
                    config.refresh =
                        time.trim_end_matches('s').trim().parse().ok().filter(|t| (REFRESH[0]..=LONGEST).contains(t));
                }
                ("hidden", list) => {
                    let named = |b: &&str| list.split([',', ' ']).any(|word| word.eq_ignore_ascii_case(b));
                    config.hidden = Some((0..BLOCKS.len()).filter(|i| named(&BLOCKS[*i])).collect());
                }
                (key, name) if key.starts_with("name.") => _ = config.names.insert(key[5..].to_string(), name.to_string()),
                _ => {}
            }
        }
        config
    }

    pub fn themes(&self) -> Option<PathBuf> {
        Some(self.folder.as_ref()?.join("themes"))
    }

    pub fn name(&self, id: &str, otherwise: &str) -> String {
        self.names.get(id).map_or(otherwise, |n| n).to_string()
    }

    /// The time between two readings in seconds.
    pub fn refresh(&self) -> f64 {
        self.refresh.unwrap_or(1.0)
    }

    pub fn every(&self) -> Duration {
        Duration::from_secs_f64(self.refresh())
    }

    /// The next longer refresh, after the longest the shortest.
    pub fn next_refresh(&mut self) -> io::Result<()> {
        let next = REFRESH.into_iter().find(|t| *t > self.refresh()).unwrap_or(REFRESH[0]);
        self.refresh = Some(next);
        self.save("refresh", &next.to_string())
    }

    /// Only the network is hidden at first, to leave more room for the rest.
    pub fn is_hidden(&self, block: usize) -> bool {
        self.hidden.as_ref().map_or(block == NETWORK, |list| list.contains(&block))
    }

    pub fn show_block(&mut self, block: usize, show: bool) -> io::Result<()> {
        let hidden: Vec<usize> = (0..BLOCKS.len()).filter(|i| if *i == block { !show } else { self.is_hidden(*i) }).collect();
        let names: Vec<&str> = hidden.iter().map(|i| BLOCKS[*i]).collect();
        self.hidden = Some(hidden);
        self.save("hidden", if names.is_empty() { "nothing".into() } else { names.join(", ") }.as_str())
    }

    pub fn save_theme(&mut self, name: &str) -> io::Result<()> {
        self.theme = Some(name.to_string());
        self.save("theme", name)
    }

    /// Changes only the line with this setting, everything else in the file stays.
    fn save(&self, key: &str, value: &str) -> io::Result<()> {
        let Some(folder) = &self.folder else { return Ok(()) };
        let file = folder.join("config");
        let text = match fs::read_to_string(&file) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(e),
        };
        let is_it = |l: &str| l.split_once('=').is_some_and(|(k, _)| k.trim() == key);
        let line = format!("{key} = {value}");
        let mut lines: Vec<&str> = text.lines().collect();
        match lines.iter().position(|l| is_it(l)) {
            Some(i) => lines[i] = &line,
            None => lines.insert(0, &line),
        }
        fs::create_dir_all(folder)?;
        // Written next to it and renamed, so that the file is never half empty.
        let new = folder.join("config.new");
        fs::write(&new, lines.join("\n") + "\n")?;
        fs::rename(new, file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saving_the_theme_keeps_the_rest() {
        let folder = env::temp_dir().join(format!("exactop-config-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("config"), "# mine\nname.nct6687/fan1 = Front\ntheme = Classic\nother = 1\n").unwrap();
        let mut config = Config::from(Some(folder.clone()));
        assert_eq!(config.theme.as_deref(), Some("Classic"));
        assert_eq!(config.name("nct6687/fan1", "Fan 1"), "Front");
        assert_eq!(config.name("x", "Fan 2"), "Fan 2");
        config.save_theme("Paper").unwrap();
        let text = fs::read_to_string(folder.join("config")).unwrap();
        fs::remove_dir_all(&folder).unwrap();
        assert_eq!(text, "# mine\nname.nct6687/fan1 = Front\ntheme = Paper\nother = 1\n");
    }

    #[test]
    fn hidden_blocks_are_remembered() {
        let folder = env::temp_dir().join(format!("exactop-hidden-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let read = |text: &str| {
            fs::write(folder.join("config"), text).unwrap();
            let config = Config::from(Some(folder.clone()));
            (0..BLOCKS.len()).filter(|i| config.is_hidden(*i)).collect::<Vec<_>>()
        };
        for (text, hidden) in [
            ("", &[5][..]),
            ("hidden = nothing", &[]),
            ("hidden =", &[]),
            ("hidden = GPU,network", &[2, 5]),
            ("hidden = cpu disks x", &[1, 4]),
        ] {
            assert_eq!(read(text), hidden, "{text:?}");
        }
        read("theme = Paper\n");
        let mut config = Config::from(Some(folder.clone()));
        let mut lines = Vec::new();
        for (block, show) in [(3, false), (NETWORK, true), (3, true)] {
            config.show_block(block, show).unwrap();
            lines.push(fs::read_to_string(folder.join("config")).unwrap());
        }
        fs::remove_dir_all(&folder).unwrap();
        assert_eq!(lines, ["temperatures, network", "temperatures", "nothing"].map(|l| format!("hidden = {l}\ntheme = Paper\n")));
    }

    #[test]
    fn the_refresh_is_checked_and_saved() {
        let folder = env::temp_dir().join(format!("exactop-refresh-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let read = |text: &str| {
            fs::write(folder.join("config"), text).unwrap();
            Config::from(Some(folder.clone()))
        };
        for (text, seconds) in
            [("", 1.0), ("refresh = 3", 3.0), ("refresh=0.5 s", 0.5), ("refresh = 0", 1.0), ("refresh = NaN", 1.0)]
        {
            assert_eq!(read(text).refresh(), seconds, "{text:?}");
        }
        for text in ["refresh = -1", "refresh = 1e9", "refresh = inf", "refresh = fast"] {
            assert_eq!(read(text).refresh(), 1.0, "{text:?}");
        }
        let mut config = read("theme = Paper\nrefresh = 3\n");
        let steps: Vec<f64> = (0..4)
            .map(|_| {
                config.next_refresh().unwrap();
                config.refresh()
            })
            .collect();
        let text = fs::read_to_string(folder.join("config")).unwrap();
        fs::remove_dir_all(&folder).unwrap();
        assert_eq!(steps, [5.0, 10.0, 0.5, 1.0]);
        assert_eq!(text, "theme = Paper\nrefresh = 1\n");
    }
}
