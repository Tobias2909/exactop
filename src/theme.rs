//! Every color of the interface. Themes are small text files, several are built in.
use std::collections::HashMap;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub fn parse(text: &str) -> Option<Rgb> {
        let hex = text.strip_prefix('#').filter(|h| h.len() == 6 && h.is_ascii())?;
        let part = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
        Some(Rgb(part(0)?, part(2)?, part(4)?))
    }

    /// `t` = 0 is this color, 1 the other one.
    pub fn mix(self, other: Rgb, t: f64) -> Rgb {
        let t = t.clamp(0.0, 1.0);
        let one = |a: u8, b: u8| (f64::from(a) * (1.0 - t) + f64::from(b) * t).round() as u8;
        Rgb(one(self.0, other.0), one(self.1, other.1), one(self.2, other.2))
    }

    fn luminance(self) -> f64 {
        let part = |v: u8| {
            let v = f64::from(v) / 255.0;
            if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * part(self.0) + 0.7152 * part(self.1) + 0.0722 * part(self.2)
    }

    /// Contrast ratio as defined by the WCAG, from 1 to 21.
    pub fn contrast(self, other: Rgb) -> f64 {
        let (a, b) = (self.luminance() + 0.05, other.luminance() + 0.05);
        a.max(b) / a.min(b)
    }
}

/// The color at `t` between 0 and 1 of a gradient.
pub fn ramp(colors: &[Rgb], t: f64) -> Rgb {
    let at = t.clamp(0.0, 0.9999) * (colors.len() - 1) as f64;
    let i = at as usize;
    colors[i].mix(colors[i + 1], at - i as f64)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub name: String,
    pub background: Rgb,
    pub panel: Rgb,
    /// Every second line of a list.
    pub row: Rgb,
    /// The empty part of bars.
    pub track: Rgb,
    pub text: Rgb,
    pub label: Rgb,
    pub dim: Rgb,
    /// Text on bright colors.
    pub ink: Rgb,
    /// Text on the bar at the top.
    pub header: Rgb,
    pub main: [Rgb; 3],
    pub cpu: [Rgb; 3],
    pub gpu: [Rgb; 3],
    /// From cold to hot.
    pub heat: [Rgb; 5],
    pub apps: [Rgb; 7],
    pub other: Rgb,
    pub zram: Rgb,
    pub kernel: Rgb,
    /// RAM of the graphics driver.
    pub graphics: Rgb,
    pub unassigned: Rgb,
    pub cached: Rgb,
    /// Behind something that was clicked.
    pub mark: Rgb,
    /// For people who have trouble with weak contrast.
    pub high_contrast: bool,
    // A theme may give every kind of hardware a color of its own. The others use `main`
    // and `cpu` for these.
    pub memory: [Rgb; 3],
    pub disks: [Rgb; 3],
    /// Coming in first, going out last.
    pub network: [Rgb; 3],
    pub temperatures: [Rgb; 3],
    pub fans: Rgb,
    pub swap: [Rgb; 2],
    pub cpu_graph: [Rgb; 3],
    pub gpu_graph: [Rgb; 3],
    pub write: Rgb,
    /// One per column of the list. Without it the bars have the color of their app.
    pub columns: Option<[Rgb; 9]>,
}

const BUILT_IN: [&str; 6] = [
    // The first one is used until another is chosen.
    include_str!("../themes/classic-color.theme"),
    include_str!("../themes/neon.theme"),
    include_str!("../themes/sunset-drive.theme"),
    include_str!("../themes/ocean.theme"),
    include_str!("../themes/forest.theme"),
    include_str!("../themes/paper.theme"),
];

impl Theme {
    pub fn parse(text: &str) -> Result<Theme, String> {
        let lines = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#'));
        let values: HashMap<&str, &str> = lines.filter_map(|l| l.split_once('=')).map(|(k, v)| (k.trim(), v.trim())).collect();
        let get = |key: &str| values.get(key).copied().ok_or(format!("\"{key}\" is missing"));
        fn many<const N: usize>(key: &str, text: &str) -> Result<[Rgb; N], String> {
            let colors: Option<Vec<Rgb>> = text.split_whitespace().map(Rgb::parse).collect();
            colors.and_then(|c| c.try_into().ok()).ok_or(format!("\"{key}\" needs {N} colors like #12ab34"))
        }
        let one = |key: &str| many::<1>(key, get(key)?).map(|c| c[0]);
        let (background, panel) = (one("background")?, one("panel")?);
        let (main, cpu, gpu): ([Rgb; 3], [Rgb; 3], [Rgb; 3]) =
            (many("main", get("main")?)?, many("cpu", get("cpu")?)?, many("gpu", get("gpu")?)?);
        let topics = values.contains_key("memory");
        let own = |key: &str, other: [Rgb; 3]| if topics { many::<3>(key, get(key)?) } else { Ok(other) };
        let (memory, disks) = (own("memory", main)?, own("disks", cpu)?);
        Ok(Theme {
            name: get("name")?.to_string(),
            background,
            panel,
            row: one("row")?,
            track: one("track")?,
            text: one("text")?,
            label: one("label")?,
            dim: one("dim")?,
            ink: one("ink")?,
            header: one("header")?,
            main,
            cpu,
            gpu,
            heat: many("heat", get("heat")?)?,
            apps: many("apps", get("apps")?)?,
            other: one("other")?,
            zram: one("zram")?,
            kernel: one("kernel")?,
            graphics: if values.contains_key("graphics") { one("graphics")? } else { gpu[1].mix(one("other")?, 0.35) },
            unassigned: one("unassigned")?,
            cached: one("cached")?,
            mark: if values.contains_key("mark") { one("mark")? } else { main[1].mix(panel, 0.45) },
            high_contrast: values.get("contrast") == Some(&"high"),
            memory,
            disks,
            network: if values.contains_key("network") { many("network", get("network")?)? } else { disks },
            temperatures: own("temperatures", main)?,
            fans: if topics { one("fans")? } else { cpu[0] },
            swap: if topics { [memory[1], memory[0]] } else { [main[1], cpu[0]] },
            cpu_graph: if topics { [cpu[2], cpu[1], cpu[0]] } else { [main[2], main[1], main[0]] },
            gpu_graph: if topics { gpu } else { [main[1], gpu[0], gpu[2]] },
            write: if topics { disks[2] } else { main[0] },
            columns: topics.then(|| {
                let (m, c, g, d) = (memory[0], cpu[0], gpu[0], disks[0]);
                [m, m, m, m, c, g, g, d, disks[2]]
            }),
        })
    }

    /// The built-in themes, then those in `folder`, and what is wrong with broken files.
    pub fn all(folder: Option<&Path>) -> (Vec<Theme>, Vec<String>) {
        let mut themes: Vec<Theme> = BUILT_IN.iter().map(|t| Theme::parse(t).expect("built-in themes are tested")).collect();
        let mut problems = Vec::new();
        let entries = folder.and_then(|f| std::fs::read_dir(f).ok()).into_iter().flatten().flatten();
        let mut files: Vec<_> = entries.map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "theme")).collect();
        files.sort();
        for file in files {
            let theme = std::fs::read_to_string(&file).map_err(|e| e.to_string()).and_then(|t| Theme::parse(&t));
            match theme {
                Ok(theme) => match themes.iter_mut().find(|t| t.name == theme.name) {
                    Some(old) => *old = theme,
                    None => themes.push(theme),
                },
                Err(why) => problems.push(format!("{}: {why}", file.file_name().unwrap_or_default().to_string_lossy())),
            }
        }
        (themes, problems)
    }

    pub fn is_light(&self) -> bool {
        self.panel.luminance() > 0.5
    }

    /// The color fading into the panel, less so where contrast matters.
    pub fn soft(&self, color: Rgb, share: f64) -> Rgb {
        color.mix(self.panel, if self.high_contrast { share * 0.25 } else { share })
    }

    /// Readable text on `color`, the first choice if it is readable.
    pub fn on(&self, color: Rgb, first: Rgb) -> Rgb {
        let other = if first == self.ink { self.text } else { self.ink };
        let least = if self.high_contrast { 7.0 } else { 3.0 };
        if first.contrast(color) >= least || first.contrast(color) > other.contrast(color) { first } else { other }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_themes_are_complete_and_readable() {
        let (themes, problems) = Theme::all(None);
        assert!(problems.is_empty() && themes.len() == BUILT_IN.len());
        assert_eq!(themes[0].name, "Classic Color");
        for t in &themes {
            for (what, color, least) in [("text", t.text, 7.0), ("label", t.label, 4.5), ("dim", t.dim, 2.0)] {
                assert!(color.contrast(t.panel) >= least, "{}: {what} has a contrast of {:.1}", t.name, color.contrast(t.panel));
            }
            for color in t.apps.iter().chain([&t.other, &t.zram, &t.graphics, &t.unassigned, &t.cached]) {
                assert!(color.contrast(t.panel) >= 2.0, "{}: {color:?} is hard to see", t.name);
                assert!(t.on(*color, t.ink).contrast(*color) >= 3.0, "{}: no readable text on {color:?}", t.name);
            }
            let least = if t.high_contrast { 12.0 } else { 4.5 };
            assert!(t.text.contrast(t.mark) >= least, "{}: marked text has {:.1}", t.name, t.text.contrast(t.mark));
            for at in 0..10 {
                assert!(t.header.contrast(ramp(&t.main, f64::from(at) / 9.0)) >= 2.5, "{}: header is hard to read", t.name);
            }
        }
    }

    /// 7 is the strictest level of the web guidelines for text, 4.5 their usual one.
    #[test]
    fn paper_has_a_high_contrast() {
        let themes = Theme::all(None).0;
        let t = themes.iter().find(|t| t.high_contrast).expect("one theme has to have it");
        assert_eq!(t.name, "Paper");
        for back in [t.panel, t.row, t.background] {
            for text in [t.text, t.label, t.dim] {
                assert!(text.contrast(back) >= 7.0, "{text:?} on {back:?} has {:.1}", text.contrast(back));
            }
            let colors =
                [&t.main[..], &t.cpu, &t.gpu, &t.heat, &t.apps, &t.memory, &t.disks, &t.network, &t.temperatures, &t.swap];
            let single = [t.other, t.zram, t.kernel, t.graphics, t.unassigned, t.cached, t.fans, t.write];
            // The background is only between the panels and below the buttons.
            for color in colors.concat().into_iter().chain(single).filter(|_| back != t.background) {
                assert!(color.contrast(back) >= 4.5, "{color:?} on {back:?} has {:.1}", color.contrast(back));
                assert!(t.on(color, t.text).contrast(color) >= 4.5, "text on {color:?}");
                assert!(color.contrast(t.mark) >= 3.0, "{color:?} while it is marked");
            }
        }
        for at in 0..10 {
            assert!(t.header.contrast(ramp(&t.main, f64::from(at) / 9.0)) >= 7.0);
        }
    }

    #[test]
    fn broken_themes_say_what_is_wrong() {
        assert_eq!(Theme::parse("name = x").unwrap_err(), "\"background\" is missing");
        let text = BUILT_IN[0].replace("#161616", "red");
        assert_eq!(Theme::parse(&text).unwrap_err(), "\"background\" needs 1 colors like #12ab34");
        assert_eq!(Rgb::parse("#12ab34"), Some(Rgb(0x12, 0xab, 0x34)));
        assert_eq!(Rgb::parse("#12ab3é"), None);
    }
}
