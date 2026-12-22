# exactop: design

A Linux system monitor for the terminal whose numbers add up. The name is "exact" and "top" sharing the t.

## The two rules above all others

1. **Accurate.** Never show old or wrong data. Every total is split completely; what has no owner is shown as "unassigned".
2. **Readable at a glance.** Pleasing to look at, instantly understood, everything on one screen.

exactop is a lightweight monitor. It only reads: it never loads kernel modules, never switches kernel features on and never touches the hardware.

## Decided

- Terminal app, written in Rust.
- Apps first (one cgroup each). Below an app every large program it started has its own line with its process ID, from 0.25 GB RAM, 1 % CPU, 5 % GPU, 0.25 GB VRAM or 5 MB/s disk traffic on. These lines are part of the app's line and not counted again. More processes of the app's own program get no line, their number stands next to its name.
- A key shows every process, also grouped below its app. Another one folds equal programs into one line, for one app or for all.
- Lines appear, leave and change places only every 5 s, their numbers are always current. A program that ended meanwhile says so and shows no old values.
- A click marks one thing, whatever it is: a line, a drive, a fan, a core, a number, a whole panel by its title. Nothing else changes, it is for showing someone what is meant. Clicking again or Esc unmarks it. Buttons and column titles do what they say, two quick clicks open an app.
- Two quick clicks on the title of the lower panel, or `f`, give it the whole page. The panels on top come back the same way or with Esc.
- What closed programs left behind has a line of its own. It is mostly cache, such as a model file that was loaded before.
- Every app has two memory numbers, with the usual names: **used** (memory the app itself occupies) and **cached** (file contents the kernel keeps in RAM for it and can drop). A memory-mapped model file is cached. zram and zswap are shown separately, because the compressed swap also takes RAM. For zswap the kernel counts it per app (`zswap` in `memory.stat`), for zram and for single processes it does not.
- Honesty: estimates carry a `~`, missing or outdated values show `—`, the sums are checked on every refresh and the result is shown. Tests create a known load (memory, video memory, busy cores, short programs, disk reads and writes) and compare.
- Everything is read every second. `r` chooses 0.5, 1, 2, 5 or 10 s and remembers it, the file `config` also takes other values up to 60 s (`refresh = 3`). CPU load and disk traffic are averages since the last reading, so a longer time misses nothing. The graphs keep an even time axis after a change. Each source may have its own interval. Sensors that take more than 0.5 ms to answer (drives, RAM modules, WLAN) are read every 5 s, because asking a drive can keep it awake.
- A freeze key for the whole screen.
- Designed for 223x57 characters, usable down to about 120x35. Graphs shrink before numbers disappear.
- One color per app everywhere, but color is never the only clue: names stand next to what they describe.
- Layout: the "cockpit", panels for memory, CPU, GPU, temperatures with fans, and disks above one app list.
- The first version runs without root. Every total is correct without it.
- CPU panel: load of both threads of every core, clock per core, chip temperature and package power. Count cores and threads separately.
- Six blocks above the list: memory, CPU, GPU, temperatures with fans, disks, network. The keys `1` to `6` (or a click on the number in the title or at the bottom) hide and show them, and the config remembers it. The others share the room, an empty row goes to the list. Network is hidden at first, because the screen is full without it. If a window is too narrow for all of a row, the last block goes and the bottom line says so.
- The seven most noticeable apps have a color. They keep it while they are among the first eleven, but a clearly larger app always gets one. "27 other apps" says how many are behind the gray part.
- Only one thing is marked at a time, but an app is one thing wherever it is clicked: its line, its parts of both bars, their names below, "most:" and the disks. One without a color is taken out of "other apps" as long as it is marked. An opened app stays marked.
- Fans, sensors, disks and connections can be renamed in `~/.config/exactop/config`, for example `name.nct6687/fan1 = Front top`.
- Every color comes from a theme (`themes/*.theme`). Built in: Classic Color (the default, neutral gray, every kind of hardware has its own color, also in the list), Neon, Sunset Drive, Ocean, Forest and Paper (black on white with a high contrast: text at least 7:1, everything else that matters at least 4.5:1). `t` switches and remembers the choice, own files go to `~/.config/exactop/themes/`. No color is written into the drawing code. A test checks the contrast of every theme.
- Opening an app replaces the list with its processes and larger graphs, the panels on top stay. Esc goes back.
- License: MIT.
- The pictures in the README come from `examples/demo.rs`, which draws invented programs whose sums add up.
- First version: RAM, swap/zram, CPU, NVIDIA and AMD GPU and VRAM, disks (read, write, busy, and which app causes it), temperatures, network per connection. Later maybe: Intel GPUs.
- With several graphics cards the one with the most video memory is shown, because loads of different cards cannot be added up. Temperatures and fans of all cards are listed.

## Sources

| Data | Source | Notes |
|---|---|---|
| App memory | cgroup `memory.current`, `memory.stat` | Anonymous memory over all cgroups matched the kernel total exactly. `memory.stat` can lag > 2 s on changes around 1 MiB, `memory.current` does not. |
| Closed apps | cgroups without processes | A group can outlive its programs, and a parent group keeps what ended groups below it used. Both are shown as closed apps, not lost. |
| Kernel memory | `/proc/meminfo`, `zoneinfo` | Slab, page tables, per-CPU data, `VmallocUsed` (contains the kernel stacks) and the free pages each CPU keeps at hand. |
| Graphics driver RAM | `GPUActive`, `GPUReclaim`; `/proc/PID/maps` | AMD's driver reports it to the kernel. NVIDIA's does not: a program with a graphics context costs 80 to 90 MiB that no counter names. Most of it is mapped by the program from `/dev/nvidiactl`, and the sum of these mappings follows the unassigned RAM (correlation 0.96 over 8 minutes). It is a lower bound, because the lists of other users' programs such as KWin need root. 0.65 of 1.5 GiB on the development PC. Reading 17 lists takes 20 ms, so it happens every 5 s. |
| App CPU | cgroup `cpu.stat` | Catches short-lived processes, which polling `/proc` misses. Take the total from the same source, or the sums differ by about a point. |
| App disk traffic | cgroup `io.stat` | Per disk. 300 MiB written and read were assigned exactly. By default systemd only counts this per app for user apps; all system services share one total in `system.slice`. Show them as "system services" and `—` per service, never as idle. Services made from a template get a slice of their own; with a single app in it the traffic is known to be from this app. A new cgroup starts counting at 0, not at its first reading. |
| Swap in RAM | `io.stat`, `/sys/block/zram*` | `io.stat` also counts pages swapped to zram as written (203 MiB seen for 204 MiB swapped). Only physical disks count as disk traffic. |
| Disk totals, busy | `/sys/block/*/stat` | Read it at the same instant as `io.stat`: a small gap already made one app show more traffic than its whole disk (247 against 239 MB/s). |
| Single processes | `/proc/PID/status`, `stat`, `io` | Read together with everything else, about 8 ms for 300 processes. Command lines are kept for up to 5 s, unless the name changes. Cached files are often shared, and `io` also counts swapping to zram, so both are estimates and not summed up. |
| Process shared memory | `smaps_rollup` | About 0.8 s for all processes; other users' processes need root. |
| GPU, VRAM | NVML | GPU % per process is a sampled estimate. About 1 to 1.4 GiB VRAM has no owner. |
| AMD GPU, VRAM | `gpu_busy_percent`, `mem_info_vram_*`, hwmon, `/proc/PID/fdinfo` | Written after the kernel's documentation and source, tested on made-up files only, not yet on a real card. The driver counts the busy time of every program exactly. Connections can be shared, so each `drm-client-id` counts once. Looking through all open files takes about 23 ms for 280 programs, so it happens every 5 s, for new programs and known users every time. KWin's files are not readable without root, its part is unassigned. |
| Network | `/sys/class/net/*/statistics` | Only connections with a device behind them, because tunnels, bridges and containers would count the same bytes twice. cgroups do not count network traffic. Per app it would take root and eBPF, so exactop does not show it. |
| Temperatures | hwmon, NVML | SATA disks only have one if the system already loaded `drivetemp`. exactop does not load it and shows `—`. |
| CPU temperature | hwmon `k10temp` | AMD reports one value per chip (`Tccd`) and `Tctl`, which is meant for fan control. There is no temperature per core. |
| CPU power | powercap | Not readable without root on every system, then `—`. |
| Fans | hwmon, NVML | Speed per fan. Boards often give no names, only numbers. |

## Code

- `parse` text formats, `cgroup`, `mem`, `cpu`, `disk`, `net`, `driver` (RAM of NVIDIA's driver), `sensors`, `gpu` (NVIDIA), `amd`, `process` one source each, `apps` names, `sample` one reading of everything, `frame` two samples turned into what is shown.
- `collect` reads in a thread of its own, `history` keeps the last minutes, `theme`, `canvas` and `term` are the drawing and the terminal, `ui` the panels, lists and keys.
- No dependencies so far. The NVIDIA library is loaded at run time and may be missing.
- `cargo test` runs everything. `tests/accuracy.rs` needs a systemd user session and compares with a real load, `tests/split.rs` checks the splitting rules on made-up samples, `tests/amd.rs` the AMD part on a made-up copy of the driver's files, `tests/screen.rs` adds up the columns on the finished screen.
- `cargo run --release --example timing` shows what one reading costs: about 20 ms of processor time with 190 groups. With all single processes the whole program needs about 40 ms per second on a busy computer, a quarter of a percent of 16 threads, and 33 MB of RAM.
