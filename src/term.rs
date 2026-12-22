//! The terminal: raw input, screen size, and putting everything back at the end.
use std::ffi::{c_int, c_ulong, c_void};
use std::fs::File;
use std::io::{self, IsTerminal, Read, Write, stdin, stdout};
use std::mem::{ManuallyDrop, MaybeUninit};
use std::os::fd::{AsRawFd, FromRawFd, RawFd};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Enter,
    Tab,
    Esc,
    Backspace,
    Up,
    Down,
    Left,
    Right,
    PageUp,
    PageDown,
    Home,
    End,
    WheelUp,
    WheelDown,
    /// The character on the screen that was clicked, from the left and from the top.
    Click(i32, i32),
    Quit,
}

/// `struct termios` of Linux on x86, ARM and RISC-V.
#[repr(C)]
#[derive(Clone, Copy)]
struct Termios {
    flags: [u32; 4],
    line: u8,
    control: [u8; 32],
    speed: [u32; 2],
}

#[repr(C)]
#[derive(Default)]
struct Size {
    rows: u16,
    columns: u16,
    pixels: [u16; 2],
}

#[repr(C)]
struct PollFd {
    fd: c_int,
    wanted: i16,
    got: i16,
}

unsafe extern "C" {
    fn tcgetattr(fd: c_int, settings: *mut Termios) -> c_int;
    fn tcsetattr(fd: c_int, when: c_int, settings: *const Termios) -> c_int;
    fn cfmakeraw(settings: *mut Termios);
    fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
    fn poll(fds: *mut PollFd, count: c_ulong, timeout: c_int) -> c_int;
    fn signal(number: c_int, handler: *const c_void) -> *const c_void;
}

static ENDED: AtomicBool = AtomicBool::new(false);
static BEFORE: Mutex<Option<Termios>> = Mutex::new(None);

extern "C" fn end(_: c_int) {
    ENDED.store(true, Ordering::Relaxed);
}

pub struct Terminal(());

/// Safe to call more than once.
fn restore() {
    if let Some(before) = BEFORE.lock().unwrap_or_else(PoisonError::into_inner).take() {
        let _ = stdout().write_all(b"\x1b[?2026l\x1b[?1006l\x1b[?1000l\x1b[0m\x1b[?7h\x1b[?25h\x1b[?1049l");
        let _ = stdout().flush();
        // SAFETY: settings read from the same terminal before.
        unsafe { tcsetattr(stdin().as_raw_fd(), 0, &before) };
    }
}

impl Terminal {
    pub fn open() -> io::Result<Terminal> {
        if !stdin().is_terminal() || !stdout().is_terminal() {
            return Err(io::Error::other("this is not a terminal, use --print for plain text"));
        }
        let mut settings = MaybeUninit::<Termios>::zeroed();
        // SAFETY: both calls only write to the given struct.
        let raw = unsafe {
            if tcgetattr(stdin().as_raw_fd(), settings.as_mut_ptr()) != 0 {
                return Err(io::Error::last_os_error());
            }
            *BEFORE.lock().unwrap_or_else(PoisonError::into_inner) = Some(settings.assume_init());
            cfmakeraw(settings.as_mut_ptr());
            settings.assume_init()
        };
        let hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            restore();
            hook(info);
        }));
        // SAFETY: the handler only sets a flag. 1, 2 and 15 are SIGHUP, SIGINT and SIGTERM.
        unsafe {
            for number in [1, 2, 15] {
                signal(number, end as *const c_void);
            }
            tcsetattr(stdin().as_raw_fd(), 0, &raw);
        }
        // Second screen, no cursor, no line wrap, and reports of the mouse.
        stdout().write_all(b"\x1b[?1049h\x1b[?25l\x1b[?7l\x1b[?1000h\x1b[?1006h")?;
        Ok(Terminal(()))
    }

    pub fn size(&self) -> (i32, i32) {
        let mut size = Size::default();
        // SAFETY: 0x5413 is TIOCGWINSZ, which fills the struct.
        unsafe { ioctl(stdout().as_raw_fd(), 0x5413, &mut size) };
        (i32::from(size.columns), i32::from(size.rows))
    }

    pub fn ended(&self) -> bool {
        ENDED.load(Ordering::Relaxed)
    }

    /// Waits for a key, for `other` to become readable, or until the time is up.
    /// Returns the keys that were pressed.
    pub fn wait(&self, other: RawFd, milliseconds: i32) -> Vec<Key> {
        let entry = |fd| PollFd { fd, wanted: 1, got: 0 };
        let mut fds = [entry(stdin().as_raw_fd()), entry(other)];
        // SAFETY: the array has two entries.
        if unsafe { poll(fds.as_mut_ptr(), 2, milliseconds) } <= 0 || fds[0].got == 0 {
            return Vec::new();
        }
        // Large enough for a quickly turned mouse wheel.
        let mut buffer = [0; 4096];
        // SAFETY: the file is never closed, standard input stays open. Its buffered
        // version could hold back keys that poll then no longer reports.
        let mut input = ManuallyDrop::new(unsafe { File::from_raw_fd(stdin().as_raw_fd()) });
        match input.read(&mut buffer) {
            Ok(n) if n > 0 => keys(&buffer[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => Vec::new(),
            // The terminal is gone.
            _ => vec![Key::Quit],
        }
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        restore();
    }
}

fn keys(bytes: &[u8]) -> Vec<Key> {
    let text = String::from_utf8_lossy(bytes);
    let mut rest = text.as_ref();
    let mut keys = Vec::new();
    while let Some(ch) = rest.chars().next() {
        rest = &rest[ch.len_utf8()..];
        if ch == '\x1b' && (rest.starts_with('[') || rest.starts_with('O')) {
            let end = rest[1..].find(|c: char| c.is_ascii_alphabetic() || c == '~').map_or(rest.len(), |i| i + 2);
            let key = match &rest[1..end] {
                "A" => Some(Key::Up),
                "B" => Some(Key::Down),
                "C" => Some(Key::Right),
                "D" => Some(Key::Left),
                "H" | "1~" => Some(Key::Home),
                "F" | "4~" => Some(Key::End),
                "5~" => Some(Key::PageUp),
                "6~" => Some(Key::PageDown),
                text => text.strip_prefix('<').and_then(mouse),
            };
            keys.extend(key);
            rest = &rest[end..];
            continue;
        }
        keys.push(match ch {
            '\r' | '\n' => Key::Enter,
            '\t' => Key::Tab,
            '\x1b' => Key::Esc,
            '\x7f' | '\x08' => Key::Backspace,
            '\x03' => Key::Quit,
            c if c.is_control() => continue,
            c => Key::Char(c),
        });
    }
    keys
}

/// Reports look like `64;10;20M`: button, column, line, and `m` when it was let go.
fn mouse(text: &str) -> Option<Key> {
    let numbers: Vec<i32> = text.strip_suffix('M')?.split(';').filter_map(|n| n.parse().ok()).collect();
    let [button, column, line] = numbers[..] else { return None };
    // Shift, Alt and Ctrl are added to the button as 4, 8 and 16.
    match button & !28 {
        0 => Some(Key::Click(column - 1, line - 1)),
        64 => Some(Key::WheelUp),
        65 => Some(Key::WheelDown),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_recognised() {
        assert_eq!(keys(b"\x1b[A\x1bOBq\r\x1b"), [Key::Up, Key::Down, Key::Char('q'), Key::Enter, Key::Esc]);
        assert_eq!(keys(b"\x1b[5~\x1b[1;5C\x03"), [Key::PageUp, Key::Quit]);
        assert_eq!(
            keys(b"\x1b[D\x1b[<65;10;20M\x1b[<0;3;7M\x1b[<0;3;7mq"),
            [Key::Left, Key::WheelDown, Key::Click(2, 6), Key::Char('q')]
        );
        assert_eq!(keys("ä\x7f".as_bytes()), [Key::Char('ä'), Key::Backspace]);
    }
}
