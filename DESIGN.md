# exactop: design

A Linux system monitor for the terminal whose numbers add up. The name is "exact" and "top" sharing the t.

## The two rules above all others

1. **Accurate.** Never show old or wrong data. Every total is split completely; what has no owner is shown as "unassigned".
2. **Readable at a glance.** Pleasing to look at, instantly understood, everything on one screen.

exactop is a lightweight monitor. It only reads: it never loads kernel modules, never switches kernel features on and never touches the hardware.

## Decided

- Terminal app, written in Rust.
- Apps first (one cgroup each), an app opens into its processes. A key switches to a flat process list.
- Every app has two memory numbers, with the usual names: **used** (memory the app itself occupies) and **cached** (file contents the kernel keeps in RAM for it and can drop). A memory-mapped model file is cached. zram is shown separately, because the compressed swap also takes RAM.
- Honesty: estimates carry a `~`, missing or outdated values show `—`, the sums are checked on every refresh and the result is shown. Tests create a known load (memory, video memory, busy cores, short programs, disk reads and writes) and compare.
- 1 s base refresh; each source may have its own interval. Sensors that take more than 0.5 ms to answer (drives, RAM modules, WLAN) are read every 5 s, because asking a drive can keep it awake.
- A freeze key for the whole screen.
- Designed for 223x57 characters, usable down to about 120x35. Graphs shrink before numbers disappear.
- One color per app everywhere, but color is never the only clue: names stand next to what they describe.
- Layout: the "cockpit", panels for memory, CPU, GPU, temperatures with fans, and disks above one app list.
- The first version runs without root. Every total is correct without it.
- CPU panel: load of both threads of every core, clock per core, chip temperature and package power. Count cores and threads separately.
- Fans, sensors and disks can be renamed in `~/.config/exactop/config`, for example `name.nct6687/fan1 = Front top`.
- Every color comes from a theme (`themes/*.theme`). Built in: Neon (the default), Sunset Drive, Ocean, Gruvbox, Classic (neutral gray) and Paper (light). `t` switches and remembers the choice, own files go to `~/.config/exactop/themes/`. No color is written into the drawing code. A test checks the contrast of every theme.
- Opening an app replaces the list with its processes and larger graphs, the panels on top stay. Esc goes back.
- License: MIT.
- First version: RAM, swap/zram, CPU, NVIDIA GPU and VRAM, disks (read, write, busy, and which app causes it), temperatures. Later: network, AMD/Intel.

## Sources

| Data | Source | Notes |
|---|---|---|
| App memory | cgroup `memory.current`, `memory.stat` | Anonymous memory over all cgroups matched the kernel total exactly. `memory.stat` can lag > 2 s on changes around 1 MiB, `memory.current` does not. |
| Closed apps | cgroups without processes | A group can outlive its programs, and a parent group keeps what ended groups below it used. Both are shown as closed apps, not lost. |
| Kernel memory | `/proc/meminfo`, `zoneinfo` | Slab, page tables, per-CPU data, `VmallocUsed` (contains the kernel stacks) and the free pages each CPU keeps at hand. About 1.5 GiB stays unassigned on the development PC. |
| App CPU | cgroup `cpu.stat` | Catches short-lived processes, which polling `/proc` misses. Take the total from the same source, or the sums differ by about a point. |
| App disk traffic | cgroup `io.stat` | Per disk. 300 MiB written and read were assigned exactly. By default systemd only counts this per app for user apps; all system services share one total in `system.slice`. Show them as "system services" and `—` per service, never as idle. A new cgroup starts counting at 0, not at its first reading. |
| Swap in RAM | `io.stat`, `/sys/block/zram*` | `io.stat` also counts pages swapped to zram as written (203 MiB seen for 204 MiB swapped). Only physical disks count as disk traffic. |
| Disk totals, busy | `/sys/block/*/stat` | Read it at the same instant as `io.stat`: a small gap already made one app show more traffic than its whole disk (247 against 239 MB/s). |
| Single processes | `/proc/PID/status`, `stat`, `io` | Only read while they are on the screen. Cached files are often shared, and `io` also counts swapping to zram, so both are estimates and not summed up. |
| Process shared memory | `smaps_rollup` | About 0.8 s for all processes; other users' processes need root. |
| GPU, VRAM | NVML | GPU % per process is a sampled estimate. About 1 to 1.4 GiB VRAM has no owner. |
| Temperatures | hwmon, NVML | SATA disks only have one if the system already loaded `drivetemp`. exactop does not load it and shows `—`. |
| CPU temperature | hwmon `k10temp` | AMD reports one value per chip (`Tccd`) and `Tctl`, which is meant for fan control. There is no temperature per core. |
| CPU power | powercap | Not readable without root on every system, then `—`. |
| Fans | hwmon, NVML | Speed per fan. Boards often give no names, only numbers. |

## Code

- `parse` text formats, `cgroup`, `mem`, `cpu`, `disk`, `sensors`, `gpu`, `process` one source each, `apps` names, `sample` one reading of everything, `frame` two samples turned into what is shown.
- `collect` reads in a thread of its own, `history` keeps the last minutes, `theme`, `canvas` and `term` are the drawing and the terminal, `ui` the panels, lists and keys.
- No dependencies so far. The NVIDIA library is loaded at run time and may be missing.
- `cargo test` runs everything. `tests/accuracy.rs` needs a systemd user session and compares with a real load, `tests/split.rs` checks the splitting rules on made-up samples, `tests/screen.rs` adds up the columns on the finished screen.
- `cargo run --release --example timing` shows what one reading costs: about 20 ms of processor time with 190 groups. The whole program needs about as much per second, and 23 MB of RAM.
