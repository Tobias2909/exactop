//! Turns cgroup paths into app names people recognise.
use crate::Paths;
use crate::cgroup::Group;
use crate::parse;
use crate::process;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    /// Started by the user.
    App,
    /// Part of the desktop session.
    Session,
    /// A system service.
    System,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Unit {
    pub kind: Kind,
    /// Desktop file or unit name, equal for all groups of the same app.
    pub id: String,
    /// A terminal tab: named after what runs in it.
    pub tab: bool,
}

const LAUNCHERS: [&str; 4] = ["flatpak-", "gnome-", "kde-", "xfce-"];

pub fn unit(path: &str) -> Unit {
    let kind = if path.contains("/session.slice/") || path.contains("/background.slice/") {
        Kind::Session
    } else if path.starts_with("/user.slice/") && (path.contains("/app.slice/") || path.contains("/session-")) {
        Kind::App
    } else if path.starts_with("/user.slice/") {
        Kind::Session
    } else {
        Kind::System
    };
    let names: Vec<String> = path.split('/').filter(|n| !n.is_empty()).map(parse::unescape).collect();
    // The last unit in the path is the app. Groups below it belong to it, except terminal tabs.
    let is_unit = |n: &&String| n.ends_with(".service") || n.ends_with(".scope");
    let last = names.iter().rev().find(is_unit).or(names.last()).cloned().unwrap_or_default();
    if last.starts_with("tab(") || last.starts_with("vte-spawn-") {
        return Unit { kind, id: path.to_string(), tab: true };
    }
    let mut units = names.iter().rev().filter(is_unit);
    let mut name = units.next().or(names.last()).cloned().unwrap_or_default();
    // Helper scopes such as "main.scope" say nothing, their parent does.
    if matches!(name.as_str(), "main.scope" | "init.scope" | "payload.scope" | "supervisor.scope") {
        name = units.next().cloned().unwrap_or(name);
    }
    Unit { kind, id: app_id(&name), tab: false }
}

fn app_id(unit: &str) -> String {
    let scope = unit.ends_with(".scope");
    let name = unit.trim_end_matches(".scope").trim_end_matches(".service");
    for engine in ["docker-", "libpod-", "crio-", "cri-containerd-"] {
        if let Some(hash) = name.strip_prefix(engine).filter(|h| h.len() == 64) {
            return format!("container {}", &hash[..12]);
        }
    }
    let Some(app) = name.strip_prefix("app-") else {
        let name = name.strip_prefix("plasma-").unwrap_or(name);
        let instance = name.split_once('@');
        // user@1000 is the user's own service manager, dbus-foo@1 is an instance.
        return instance.filter(|(n, _)| *n != "user").map_or(name, |(n, _)| n).to_string();
    };
    let mut app = app.split_once('@').map_or(app, |(id, _)| id);
    if scope && let Some((id, _)) = app.rsplit_once('-').filter(|(_, n)| n.bytes().all(|b| b.is_ascii_digit())) {
        app = id;
    }
    if let Some((_, id)) = app.strip_prefix("dbus-:").and_then(|rest| rest.split_once('-')) {
        app = id;
    }
    LAUNCHERS.iter().find_map(|l| app.strip_prefix(l)).unwrap_or(app).to_string()
}

/// `org.kde.dolphin` becomes `dolphin`.
fn short(id: &str) -> &str {
    let parts: Vec<&str> = id.split('.').collect();
    if parts.len() < 3 || id.contains(' ') {
        return id;
    }
    let generic = ["desktop", "nogpu", "app", "client"];
    parts.iter().rev().find(|p| !generic.contains(p)).unwrap_or(&id)
}

/// Steam calls a game `steam-app123` and keeps its name in a small file next to it.
fn steam_game(steam: &Path, id: &str) -> Option<String> {
    let number: u64 = id.strip_prefix("steam-app")?.parse().ok()?;
    // Lines look like `"name"   "The Game"`.
    let values = |file: PathBuf, key: &str| -> Vec<String> {
        let text = parse::read(file).unwrap_or_default();
        let value =
            |line: &str| Some(line.trim().strip_prefix(key)?.trim().strip_prefix('"')?.strip_suffix('"')?.replace('\\', ""));
        text.lines().filter_map(value).collect()
    };
    let libraries = values(steam.join("steamapps/libraryfolders.vdf"), "\"path\"");
    [steam.to_path_buf()].into_iter().chain(libraries.into_iter().map(PathBuf::from)).find_map(|library| {
        let found = values(library.join(format!("steamapps/appmanifest_{number}.acf")), "\"name\"");
        found.into_iter().find(|name| !name.is_empty())
    })
}

#[derive(Default)]
pub struct Names {
    folders: Vec<PathBuf>,
    /// Where Steam may be installed.
    steam: Vec<PathBuf>,
    desktop: HashMap<String, Option<String>>,
    /// Tab names, kept as long as the same processes run in the tab.
    tabs: HashMap<u64, (Vec<i32>, String)>,
}

impl Names {
    pub fn new() -> Self {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let user = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| Some(home.as_ref()?.join(".local/share")));
        let flatpak_steam = home.map(|h| h.join(".var/app/com.valvesoftware.Steam/.local/share"));
        let steam = user.iter().chain(&flatpak_steam).map(|f| f.join("Steam")).collect();
        let system = std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
        let flatpak = PathBuf::from("/var/lib/flatpak/exports/share");
        let folders = user.into_iter().chain(system.split(':').map(PathBuf::from)).chain([flatpak]);
        Names { folders: folders.map(|f| f.join("applications")).collect(), steam, ..Names::default() }
    }

    /// A key that is equal for groups of the same app, and the name to show.
    pub fn name(&mut self, paths: &Paths, group: &Group, unit: &Unit) -> (String, String) {
        if unit.tab {
            let name = self.tab(paths, group);
            return (name.clone(), name);
        }
        (unit.id.clone(), self.desktop_name(&unit.id).unwrap_or_else(|| short(&unit.id).to_string()))
    }

    fn desktop_name(&mut self, id: &str) -> Option<String> {
        if let Some(known) = self.desktop.get(id) {
            return known.clone();
        }
        let name = self.folders.iter().find_map(|folder| {
            let text = parse::read(folder.join(format!("{id}.desktop")))?;
            let entry = text.split("[Desktop Entry]").nth(1)?;
            let line = entry.lines().skip(1).take_while(|l| !l.starts_with('[')).find_map(|l| l.strip_prefix("Name="))?;
            Some(line.trim().to_string())
        });
        let name = name.or_else(|| self.steam.iter().find_map(|steam| steam_game(steam, id)));
        self.desktop.insert(id.to_string(), name.clone());
        name
    }

    /// The program in the tab and its folder, such as `vim · notes`.
    fn tab(&mut self, paths: &Paths, group: &Group) -> String {
        if let Some((_, name)) = self.tabs.get(&group.id).filter(|(pids, _)| *pids == group.pids) {
            return name.clone();
        }
        let stats: HashMap<i32, _> = group.pids.iter().filter_map(|p| Some((*p, process::stat(paths, *p)?))).collect();
        let shells = ["bash", "zsh", "fish", "sh", "dash", "nu", "tcsh", "ksh"];
        let mut at = stats.iter().filter(|(_, s)| !stats.contains_key(&s.parent)).min_by_key(|(_, s)| s.start).map(|(p, _)| *p);
        while let Some(pid) = at.filter(|p| shells.contains(&stats[p].name.as_str())) {
            match stats.iter().filter(|(_, s)| s.parent == pid).min_by_key(|(_, s)| s.start) {
                Some((child, _)) => at = Some(*child),
                None => break,
            }
        }
        let name = at.map_or_else(
            || "terminal tab".to_string(),
            |pid| {
                let folder = std::fs::read_link(paths.proc.join(format!("{pid}/cwd"))).ok();
                let home = std::env::var_os("HOME").map(PathBuf::from);
                let folder = match folder {
                    Some(f) if Some(&f) == home.as_ref() => Some("~".to_string()),
                    Some(f) => f.file_name().map(|n| n.to_string_lossy().into_owned()),
                    None => None,
                };
                folder.map_or_else(|| stats[&pid].name.clone(), |f| format!("{} · {f}", stats[&pid].name))
            },
        );
        self.tabs.insert(group.id, (group.pids.clone(), name.clone()));
        name
    }

    /// Forgets tabs that are gone.
    pub fn keep(&mut self, groups: &[Group]) {
        self.tabs.retain(|id, _| groups.iter().any(|g| g.id == *id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const APPS: &str = "/user.slice/user-1000.slice/user@1000.service/app.slice/";

    fn id(leaf: &str) -> String {
        unit(&format!("{APPS}{leaf}")).id
    }

    #[test]
    fn app_units_lose_launcher_and_number() {
        assert_eq!(id("app-zen@0123456789.service"), "zen");
        assert_eq!(id("app-flatpak-org.gnome.clocks-1234567890.scope"), "org.gnome.clocks");
        assert_eq!(id(r"app-proton\x2dmail@1a2b.service"), "proton-mail");
        assert_eq!(id("app-discord-1234567.scope"), "discord");
        assert_eq!(id("app-org.kde.konsole-12.scope/main.scope"), "org.kde.konsole");
        assert_eq!(id(r"app-dbus\x2d:1.2\x2dorg.kde.kwalletd@0.service"), "org.kde.kwalletd");
    }

    #[test]
    fn tabs_are_their_own_apps() {
        assert!(unit(&format!("{APPS}app-org.kde.konsole-12.scope/tab(34).scope")).tab);
    }

    #[test]
    fn kinds_follow_the_slice() {
        assert_eq!(unit("/system.slice/sshd.service"), Unit { kind: Kind::System, id: "sshd".into(), tab: false });
        assert_eq!(
            unit("/user.slice/user-1000.slice/user@1000.service/session.slice/plasma-kwin_wayland.service").kind,
            Kind::Session
        );
        assert_eq!(id("x.service"), "x");
        assert_eq!(unit(&format!("/system.slice/docker-{}.scope", "a".repeat(64))).id, "container aaaaaaaaaaaa");
        assert_eq!(unit("/user.slice/user-1000.slice/user@1000.service/init.scope").id, "user@1000");
    }

    #[test]
    fn steam_games_have_their_real_name() {
        let base = std::env::temp_dir().join(format!("exactop-steam-{}", std::process::id()));
        let (steam, other) = (base.join("Steam"), base.join("other disk"));
        let write = |file: PathBuf, text: String| {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        };
        let list = format!("\"libraryfolders\"\n{{\n\t\"1\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n}}\n", other.display());
        write(steam.join("steamapps/libraryfolders.vdf"), list);
        let game = |name: &str| format!("\"AppState\"\n{{\n\t\"appid\"\t\t\"1\"\n\t\"name\"\t\t\"{name}\"\n}}\n");
        write(steam.join("steamapps/appmanifest_100.acf"), game("First Game"));
        write(other.join("steamapps/appmanifest_200.acf"), game(r#"The \"Second\" Game"#));
        assert_eq!(steam_game(&steam, "steam-app100").as_deref(), Some("First Game"));
        assert_eq!(steam_game(&steam, "steam-app200").as_deref(), Some("The \"Second\" Game"));
        // Not installed, not a game, and no Steam at all.
        assert_eq!(steam_game(&steam, "steam-app300"), None);
        assert_eq!(steam_game(&steam, "steam"), None);
        assert_eq!(steam_game(&base.join("nothing"), "steam-app100"), None);
        std::fs::remove_dir_all(&base).unwrap();
        assert_eq!(id("app-steam-app100-4242.scope"), "steam-app100");
    }

    #[test]
    fn long_ids_become_short_names() {
        assert_eq!(short("org.kde.dolphin"), "dolphin");
        assert_eq!(short("com.rtosta.zapzap.nogpu"), "zapzap");
        assert_eq!(short("proton-mail"), "proton-mail");
    }
}
