//! Creates a known load for the accuracy tests. Prints "ready", then does one step for
//! every line on standard input and answers with "done".
use std::ffi::{CString, c_char, c_int, c_uint, c_void};
use std::fs::File;
use std::io::{BufRead, Read, Write, stdin, stdout};
use std::time::{Duration, Instant};

const MIB: usize = 1 << 20;

/// Data that cannot be compressed, so that file system and zram do not shrink it.
fn noise(mib: usize) -> Vec<u8> {
    let mut x = 0x9e37_79b9_7f4a_7c15_u64;
    let mut out = Vec::with_capacity(mib * MIB);
    while out.len() < mib * MIB {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        out.extend_from_slice(&x.to_le_bytes());
    }
    out
}

unsafe extern "C" {
    fn dlopen(file: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
    fn posix_fadvise(fd: c_int, offset: i64, len: i64, advice: c_int) -> c_int;
}

fn cuda(library: *mut c_void, name: &str) -> *mut c_void {
    let name = CString::new(name).unwrap();
    unsafe { dlsym(library, name.as_ptr()) }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let size: usize = args[2].parse().unwrap();
    let mut keep: Vec<Vec<u8>> = Vec::new();
    let mut step: Box<dyn FnMut()> = match args[1].as_str() {
        "ram" => Box::new(move || keep.push(noise(size))),
        "write" => {
            let data = noise(size);
            let path = args[3].clone();
            Box::new(move || {
                let mut file = File::create(&path).unwrap();
                file.write_all(&data).unwrap();
                file.sync_all().unwrap();
            })
        }
        "read" => {
            use std::os::fd::AsRawFd;
            let mut file = File::create(&args[3]).unwrap();
            file.write_all(&noise(size)).unwrap();
            file.sync_all().unwrap();
            // 4 is POSIX_FADV_DONTNEED: forget the contents, so that they are read again.
            unsafe { posix_fadvise(file.as_raw_fd(), 0, 0, 4) };
            let path = args[3].clone();
            Box::new(move || {
                let mut buffer = vec![0; MIB];
                let mut file = File::open(&path).unwrap();
                while file.read(&mut buffer).unwrap() > 0 {}
            })
        }
        "burn" => {
            for _ in 0..size {
                std::thread::spawn(|| while std::hint::black_box(true) {});
            }
            Box::new(|| {})
        }
        // Many programs that each live for a few milliseconds.
        "short" => Box::new(move || {
            let end = Instant::now() + Duration::from_secs(size as u64);
            let me = std::env::current_exe().unwrap();
            while Instant::now() < end {
                std::process::Command::new(&me).args(["blink", "8"]).status().unwrap();
            }
        }),
        "blink" => {
            let end = Instant::now() + Duration::from_millis(size as u64);
            while Instant::now() < end {}
            return;
        }
        "vram" => {
            let file = CString::new("libcuda.so.1").unwrap();
            let library = unsafe { dlopen(file.as_ptr(), 2) };
            if library.is_null() {
                println!("missing");
                return;
            }
            unsafe {
                let init: extern "C" fn(c_uint) -> c_int = std::mem::transmute(cuda(library, "cuInit"));
                let create: extern "C" fn(*mut *mut c_void, c_uint, c_int) -> c_int =
                    std::mem::transmute(cuda(library, "cuCtxCreate_v2"));
                let alloc: extern "C" fn(*mut u64, usize) -> c_int = std::mem::transmute(cuda(library, "cuMemAlloc_v2"));
                let mut context = std::ptr::null_mut();
                if init(0) != 0 || create(&mut context, 0, 0) != 0 {
                    println!("missing");
                    return;
                }
                Box::new(move || {
                    let mut address = 0;
                    assert_eq!(alloc(&mut address, size * MIB), 0);
                })
            }
        }
        other => panic!("unknown load {other}"),
    };
    println!("ready");
    stdout().flush().unwrap();
    for line in stdin().lock().lines() {
        if line.is_err() {
            break;
        }
        step();
        println!("done");
        stdout().flush().unwrap();
    }
}
