//! NVIDIA graphics cards through the driver's own library, loaded at run time.
//! Without the driver there are simply no cards.
use std::collections::{HashMap, HashSet};
use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_ulonglong, c_void};
use std::mem::{size_of, transmute_copy};
use std::ptr::null_mut;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, Default)]
pub struct Gpu {
    pub name: String,
    /// Part of the processor, not a card.
    pub inside: bool,
    pub percent: Option<u32>,
    /// Used by programs and the driver, without the part in `reserved`.
    pub vram_used: Option<u64>,
    pub vram_total: Option<u64>,
    /// Held back by the driver, never usable.
    pub vram_reserved: Option<u64>,
    pub celsius: Option<u32>,
    pub watts: Option<f32>,
    pub fans: Vec<u32>,
    pub vram_by_pid: HashMap<i32, u64>,
    /// NVIDIA's driver samples this about every 0.2 s, so it is an estimate.
    pub percent_by_pid: HashMap<i32, f64>,
    /// Programs that may use the card, but only root can see that.
    pub hidden: HashSet<i32>,
}

impl Gpu {
    /// The samples of the programs do not cover the same moments as the total. If they add
    /// up to more, they are scaled down to it.
    pub fn percent_of(&self, pid: i32) -> f64 {
        let sum: f64 = self.percent_by_pid.values().sum();
        let scale = self.percent.map(f64::from).filter(|p| sum > *p).map_or(1.0, |p| p / sum);
        self.percent_by_pid.get(&pid).map_or(0.0, |p| p * scale)
    }
}

type Device = *mut c_void;

#[repr(C)]
struct Memory {
    total: c_ulonglong,
    free: c_ulonglong,
    used: c_ulonglong,
}
#[repr(C)]
struct Memory2 {
    version: c_uint,
    total: c_ulonglong,
    reserved: c_ulonglong,
    free: c_ulonglong,
    used: c_ulonglong,
}
#[repr(C)]
struct Utilization {
    gpu: c_uint,
    memory: c_uint,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct Process {
    pid: c_uint,
    vram: c_ulonglong,
    instance: c_uint,
    compute_instance: c_uint,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct ProcessSample {
    pid: c_uint,
    time: c_ulonglong,
    gpu: c_uint,
    memory: c_uint,
    encoder: c_uint,
    decoder: c_uint,
}
#[repr(C)]
struct FanSpeed {
    version: c_uint,
    fan: c_uint,
    rpm: c_uint,
}

const fn version<T>(number: u32) -> c_uint {
    size_of::<T>() as c_uint | (number << 24)
}

unsafe extern "C" {
    fn dlopen(file: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
}

pub struct Nvml {
    library: *mut c_void,
    devices: Vec<(Device, String)>,
}

/// Looks a function up by name and calls it. `None` if it is missing or reports an error.
macro_rules! call {
    ($self:ident, $name:literal, ($($kind:ty),*), $($value:expr),*) => {{
        let address = $self.symbol($name);
        (!address.is_null()).then(|| {
            // SAFETY: the signatures below are those of nvml.h.
            let function: unsafe extern "C" fn($($kind),*) -> c_int = unsafe { transmute_copy(&address) };
            unsafe { function($($value),*) }
        }).filter(|code| *code == 0)
    }};
}

impl Nvml {
    pub fn load() -> Option<Self> {
        let file = CString::new("libnvidia-ml.so.1").ok()?;
        // SAFETY: plain library load, 2 is RTLD_NOW.
        let library = unsafe { dlopen(file.as_ptr(), 2) };
        if library.is_null() {
            return None;
        }
        let mut nvml = Nvml { library, devices: Vec::new() };
        call!(nvml, "nvmlInit_v2", (),)?;
        let mut count: c_uint = 0;
        call!(nvml, "nvmlDeviceGetCount_v2", (*mut c_uint), &mut count)?;
        for i in 0..count {
            let mut device: Device = null_mut();
            if call!(nvml, "nvmlDeviceGetHandleByIndex_v2", (c_uint, *mut Device), i, &mut device).is_none() {
                continue;
            }
            let mut name = [0 as c_char; 96];
            let known = call!(nvml, "nvmlDeviceGetName", (Device, *mut c_char, c_uint), device, name.as_mut_ptr(), 96);
            // SAFETY: the driver ends the name with a zero byte inside the buffer.
            let name = known.map(|_| unsafe { CStr::from_ptr(name.as_ptr()) }.to_string_lossy().into_owned());
            nvml.devices.push((device, name.unwrap_or_else(|| format!("GPU {}", i + 1))));
        }
        Some(nvml)
    }

    fn symbol(&self, name: &str) -> *mut c_void {
        // SAFETY: the library stays loaded for the life of the program.
        CString::new(name).map_or(null_mut(), |n| unsafe { dlsym(self.library, n.as_ptr()) })
    }

    pub fn read(&self) -> Vec<Gpu> {
        self.devices.iter().map(|(device, name)| self.read_one(*device, name)).collect()
    }

    fn read_one(&self, device: Device, name: &str) -> Gpu {
        let mut gpu = Gpu { name: name.to_string(), ..Gpu::default() };
        let mut load = Utilization { gpu: 0, memory: 0 };
        gpu.percent =
            call!(self, "nvmlDeviceGetUtilizationRates", (Device, *mut Utilization), device, &mut load).map(|_| load.gpu);
        let mut memory = Memory2 { version: version::<Memory2>(2), total: 0, reserved: 0, free: 0, used: 0 };
        if call!(self, "nvmlDeviceGetMemoryInfo_v2", (Device, *mut Memory2), device, &mut memory).is_some() {
            gpu.vram_used = Some(memory.used);
            gpu.vram_total = Some(memory.total);
            gpu.vram_reserved = Some(memory.reserved);
        } else {
            let mut memory = Memory { total: 0, free: 0, used: 0 };
            if call!(self, "nvmlDeviceGetMemoryInfo", (Device, *mut Memory), device, &mut memory).is_some() {
                gpu.vram_used = Some(memory.used);
                gpu.vram_total = Some(memory.total);
            }
        }
        let mut number: c_uint = 0;
        gpu.celsius =
            call!(self, "nvmlDeviceGetTemperature", (Device, c_uint, *mut c_uint), device, 0, &mut number).map(|_| number);
        gpu.watts =
            call!(self, "nvmlDeviceGetPowerUsage", (Device, *mut c_uint), device, &mut number).map(|_| number as f32 / 1000.0);
        let mut fans: c_uint = 0;
        call!(self, "nvmlDeviceGetNumFans", (Device, *mut c_uint), device, &mut fans);
        for fan in 0..fans {
            let mut speed = FanSpeed { version: version::<FanSpeed>(1), fan, rpm: 0 };
            if call!(self, "nvmlDeviceGetFanSpeedRPM", (Device, *mut FanSpeed), device, &mut speed).is_some() {
                gpu.fans.push(speed.rpm);
            }
        }
        for list in ["nvmlDeviceGetComputeRunningProcesses_v3", "nvmlDeviceGetGraphicsRunningProcesses_v3"] {
            for process in self.processes(device, list) {
                // A program using both kinds is in both lists with the same amount.
                if process.vram != c_ulonglong::MAX {
                    let vram = gpu.vram_by_pid.entry(process.pid as i32).or_default();
                    *vram = (*vram).max(process.vram);
                }
            }
        }
        gpu.percent_by_pid = self.loads(device);
        gpu
    }

    fn processes(&self, device: Device, list: &str) -> Vec<Process> {
        let address = self.symbol(list);
        if address.is_null() {
            return Vec::new();
        }
        // SAFETY: signature from nvml.h.
        let function: unsafe extern "C" fn(Device, *mut c_uint, *mut Process) -> c_int = unsafe { transmute_copy(&address) };
        let mut buffer = vec![Process { pid: 0, vram: 0, instance: 0, compute_instance: 0 }; 64];
        loop {
            let mut count = buffer.len() as c_uint;
            // SAFETY: `count` tells the driver how many entries fit.
            match unsafe { function(device, &mut count, buffer.as_mut_ptr()) } {
                0 => {
                    buffer.truncate(count as usize);
                    return buffer;
                }
                // 7 means the buffer was too small.
                7 if buffer.len() < 4096 => buffer.resize(buffer.len() * 2, buffer[0]),
                _ => return Vec::new(),
            }
        }
    }

    fn loads(&self, device: Device) -> HashMap<i32, f64> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_micros() as u64);
        let mut buffer = vec![ProcessSample { pid: 0, time: 0, gpu: 0, memory: 0, encoder: 0, decoder: 0 }; 256];
        let mut count = buffer.len() as c_uint;
        let since = now.saturating_sub(1_100_000);
        let done = call!(
            self,
            "nvmlDeviceGetProcessUtilization",
            (Device, *mut ProcessSample, *mut c_uint, c_ulonglong),
            device,
            buffer.as_mut_ptr(),
            &mut count,
            since
        );
        if done.is_none() {
            return HashMap::new();
        }
        buffer.truncate(count as usize);
        // The driver also returns samples that are several seconds old.
        buffer.iter().filter(|s| s.time >= since && s.gpu <= 100).map(|s| (s.pid as i32, f64::from(s.gpu))).collect()
    }
}
