<h1><img src="icons/io.github.tobias2909.exactop.svg" width="40" height="40" align="absmiddle" alt=""> exactop</h1>

A hardware monitor for the Linux terminal whose numbers add up. It shows what
your computer is doing right now and which program is behind it, on one screen.
When 18.7 GiB of memory are in use, the lines below add up to exactly
18.7 GiB, and the same goes for the processor, the graphics card and every
disk.

I made exactop mainly for my own use, because I wanted to know what fills my
memory and could never get the numbers of other monitors to match. It is shared
as it is, in case it helps someone else.

![exactop with memory, CPU, GPU, temperatures, fans, disks and the list of apps](docs/overview.png)

*Everything on one screen. The programs in these pictures are invented.*

## Features

* **Apps instead of hundreds of processes.** All processes of an app are one
  line, with every large program it started below it
* **Memory split completely** into what each app uses, what it only keeps
  cached, compressed swap (zram and zswap), the kernel, the graphics driver and
  what closed programs left behind. With zswap, the list also shows how much of
  its RAM each app needs. Whatever has no owner is shown as unassigned and never
  hidden
* **CPU** with both threads of every core, clock, temperature and power
* **GPU and VRAM** split by app, for NVIDIA and AMD
* **Disks** with reading, writing, how busy each one is, its temperature and
  which app causes the traffic
* **Temperatures and fans**, each fan on its own, with names you can change
* **Network** with download and upload of every connection. Hidden at first,
  `6` shows it
* **Only what you want to see.** The keys `1` to `6` hide or show each block, and
  the others take the room
* Lines only move every five seconds, so there is time to read them, while the
  numbers in them are always current. `Space` freezes the whole screen
* Every process with its ID behind `Tab`, equal programs folded into one line
  with `←`, a search by name or ID, and sorting by name or any column
* An app opens with a double click and shows its processes and its last minutes
* The list takes over the whole page with `f` or a double click on its title
* A click on an app marks it everywhere at once: its line, its part of the
  memory and video memory, and the disks it keeps busy
* A click also marks anything else on the screen, a fan, a core or a single
  number, to show somebody else what you mean
* Reads every second, or anything from half a second to a minute
* Six themes, one of them made for a high contrast, and your own as a small
  text file

<p>
<img src="docs/whole.png" width="49%" alt="All processes over the whole page">
<img src="docs/app.png" width="49%" alt="One app with its graphs and processes">
</p>

*Every process over the whole page, and one app opened.*

![The same screen in all six themes](docs/themes.png)

*Classic Color, Neon, Sunset Drive, Ocean, Forest and Paper, the one with the
high contrast. `t` switches between them.*

## Why the numbers add up

Programs share memory, so the numbers of single processes cannot be added up,
and a program that only lives for a moment is gone before a monitor looks at
it. On a system with systemd every app sits in a group of its own, and the
kernel counts memory, processor time and disk traffic for the whole group.
exactop reads those counters and compares them with the totals.

It is honest about the rest:

* `~` marks an estimate, for example the GPU load of a single program
* `—` means not known. An old value is never shown instead
* Some memory has no owner in the kernel's books, mostly what drivers take.
  It has a line of its own. NVIDIA's driver does not say what it takes for
  programs, so exactop shows the part that can be seen, with a `~`
* The kernel counts the disk traffic of system services only together, and
  network traffic only per connection, not per app

The tests put a known load on memory, processor, disks and the graphics card
and compare it with what exactop shows.

## Install

exactop needs Linux with systemd and a terminal with true colour and at least
110 by 32 characters. It has no dependencies apart from Rust 1.88 or newer to
build it.

```sh
cargo install --root ~/.local --git https://github.com/Tobias2909/exactop
exactop
```

It runs without root, only reads and never changes anything on your hardware.
`?` explains every number and every key.

NVIDIA cards need NVIDIA's own driver, AMD cards the `amdgpu` driver of the
kernel. The AMD part is new, so I am glad about reports.

### If something is missing

exactop shows what the kernel tells every user. Some things need a setting
that exactop does not change for you:

* **Fans of the mainboard:** the driver for the sensor chip often has to be
  loaded by hand. `sudo sensors-detect` from lm_sensors finds the right one, for
  example `nct6775`
* **Temperature of SATA disks:** needs the kernel module `drivetemp`
* **Power of the processor:** only root can read it, because it can give away
  what programs calculate. If you accept that, this line in
  `/etc/udev/rules.d/99-powercap.rules` lets everyone read it after a restart:
  `SUBSYSTEM=="powercap", KERNEL=="intel-rapl*", RUN+="/usr/bin/chmod a+r /sys/%p/energy_uj"`
* **What the desktop itself does on an AMD card:** only root can see that for
  `kwin_wayland` and system services. They get a `—`, or a `~` if a part is
  known, and the rest counts as unassigned

## Settings

The theme, the refresh and hidden blocks are saved when you change them. Everything else goes
into `~/.config/exactop/config`.

```ini
theme = Classic Color
refresh = 1
hidden = network
name.nct6687/fan1 = Front top
name.nvme0n1 = Games
name.enp5s0 = Router
```

Mainboards rarely say which fan is which, so fans, sensors, disks and connections
can get a name here. Your own themes go into `~/.config/exactop/themes/`, and every file
in [themes](themes) works as a start.

## License

MIT. See [LICENSE](LICENSE).
