//! AMD graphics cards, checked on a made-up copy of the driver's files.
use exactop::Paths;
use exactop::amd::Amd;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

struct Tree(PathBuf);

impl Tree {
    fn new(name: &str) -> Tree {
        let base = std::env::temp_dir().join(format!("exactop-{name}-{}", std::process::id()));
        fs::create_dir_all(base.join("sys/class/drm")).unwrap();
        fs::create_dir_all(base.join("proc")).unwrap();
        Tree(base)
    }

    fn paths(&self) -> Paths {
        Paths { proc: self.0.join("proc"), sys: self.0.join("sys") }
    }

    fn write(&self, file: &str, text: &str) {
        let file = self.0.join(file);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }

    fn card(&self, number: u32, slot: &str, files: &[(&str, &str)]) {
        let device = format!("sys/devices/pci0000:00/{slot}");
        for (file, text) in files {
            self.write(&format!("{device}/{file}"), text);
        }
        fs::create_dir_all(self.0.join(format!("sys/class/drm/card{number}"))).unwrap();
        symlink(self.0.join(device), self.0.join(format!("sys/class/drm/card{number}/device"))).unwrap();
    }

    fn open(&self, pid: i32, fd: i32, slot: &str, client: u64, vram_kib: u64, busy: Duration) {
        let text = format!(
            "pos:\t0\nflags:\t02100002\ndrm-driver:\tamdgpu\ndrm-client-id:\t{client}\ndrm-pdev:\t{slot}\n\
             drm-memory-vram:\t{vram_kib} KiB\ndrm-memory-gtt: \t99 KiB\ndrm-engine-gfx:\t{} ns\n",
            busy.as_nanos()
        );
        self.write(&format!("proc/{pid}/fdinfo/{fd}"), &text);
        let link = self.0.join(format!("proc/{pid}/fd/{fd}"));
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        if link.symlink_metadata().is_err() {
            symlink(Path::new("/dev/dri/renderD128"), link).unwrap();
        }
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const CARD: &str = "0000:03:00.0";
const SMALL: &str = "0000:0e:00.0";

fn tree(name: &str) -> Tree {
    let tree = Tree::new(name);
    tree.card(
        1,
        CARD,
        &[
            ("gpu_busy_percent", "40\n"),
            ("mem_info_vram_used", "3221225472\n"),
            ("mem_info_vram_total", "17163091968\n"),
            ("hwmon/hwmon4/temp1_input", "51000\n"),
            ("hwmon/hwmon4/power1_average", "87500000\n"),
            ("hwmon/hwmon4/fan1_input", "1210\n"),
        ],
    );
    // The graphics inside the processor: no fan, and another name for its power.
    tree.card(
        2,
        SMALL,
        &[
            ("gpu_busy_percent", "0\n"),
            ("mem_info_vram_used", "20000000\n"),
            ("mem_info_vram_total", "536870912\n"),
            ("hwmon/hwmon2/power1_input", "9000000\n"),
            ("hwmon/hwmon2/in1_input", "700\n"),
        ],
    );
    tree
}

#[test]
fn a_card_shows_what_its_driver_says() {
    let tree = tree("amd-card");
    let gpus = Amd::find(&tree.paths()).unwrap().read(&tree.paths(), &[]);
    let big = &gpus[0];
    assert_eq!((big.percent, big.vram_used, big.vram_total), (Some(40), Some(3 << 30), Some(17_163_091_968)));
    assert_eq!((big.celsius, big.watts, big.fans.clone()), (Some(51), Some(87.5), vec![1210]));
    assert_eq!((gpus[1].watts, gpus[1].celsius, gpus[1].fans.len()), (Some(9.0), None, 0));

    assert_eq!((gpus[0].inside, gpus[1].inside), (false, true));

    // A card that is switched off has no values, not old ones and not zero.
    tree.write(&format!("sys/devices/pci0000:00/{CARD}/power/runtime_status"), "suspended\n");
    let off = &Amd::find(&tree.paths()).unwrap().read(&tree.paths(), &[])[0];
    assert_eq!((off.percent, off.vram_used, off.celsius, off.watts), (None, None, None, None));
}

#[test]
fn programs_get_their_load_and_memory_once() {
    let (tree, start) = (tree("amd-programs"), Instant::now());
    let ms = Duration::from_millis;
    tree.open(100, 5, CARD, 7, 1024, ms(5_000));
    // The same connection again, also in another program, and a second one of its own.
    tree.open(100, 6, CARD, 7, 1024, ms(5_000));
    tree.open(200, 9, CARD, 7, 1024, ms(5_000));
    tree.open(200, 10, CARD, 8, 2048, ms(100));
    tree.open(300, 3, SMALL, 7, 512, ms(0));
    let pids = [300, 200, 100, 400];
    let mut amd = Amd::find(&tree.paths()).unwrap();
    let first = amd.read(&tree.paths(), &pids);
    let read = Instant::now();
    assert!(first[0].percent_by_pid.is_empty(), "one look is not enough for a load");
    assert_eq!(first[0].vram_by_pid, [(100, 1 << 20), (200, 2 << 20)].into());
    assert_eq!(first[1].vram_by_pid, [(300, 512 << 10)].into());

    std::thread::sleep(ms(200));
    tree.open(100, 5, CARD, 7, 4096, ms(5_050));
    tree.open(100, 6, CARD, 7, 4096, ms(5_050));
    // Lower than before, which the driver allows for a moment. It must not count as load.
    tree.open(200, 10, CARD, 8, 2048, ms(90));
    let (least, second) = (read.elapsed(), amd.read(&tree.paths(), &pids));
    let most = start.elapsed();
    let load = second[0].percent_by_pid[&100];
    let expected = |time: Duration| 100.0 * 0.05 / time.as_secs_f64();
    assert!((expected(most)..=expected(least)).contains(&load), "{load}");
    assert_eq!((second[0].percent_by_pid[&200], second[0].vram_by_pid[&100]), (0.0, 4 << 20));

    // A program that has just started is found at once.
    tree.open(500, 4, CARD, 10, 100, ms(1));
    let third = amd.read(&tree.paths(), &[100, 200, 300, 500]);
    assert_eq!(third[0].vram_by_pid[&500], 100 << 10);
}

#[test]
fn a_program_only_root_can_look_into_is_not_known() {
    let tree = tree("amd-hidden");
    tree.open(100, 5, CARD, 7, 1024, Duration::ZERO);
    tree.open(200, 5, CARD, 8, 1024, Duration::ZERO);
    let folder = tree.0.join("proc/200/fd");
    let allow = |mode| fs::set_permissions(&folder, fs::Permissions::from_mode(mode)).unwrap();
    allow(0o000);
    let mut amd = Amd::find(&tree.paths()).unwrap();
    // 300 does not exist any more, which is something else.
    for _ in 0..2 {
        let gpu = &amd.read(&tree.paths(), &[100, 200, 300])[0];
        assert_eq!((gpu.hidden.clone(), gpu.vram_by_pid.len()), ([200].into(), 1));
    }
    allow(0o700);
}

#[test]
fn a_computer_without_amd_has_no_cards() {
    let tree = Tree::new("amd-none");
    tree.card(0, "0000:01:00.0", &[("vendor", "0x10de\n")]);
    assert!(Amd::find(&tree.paths()).is_none());
}
