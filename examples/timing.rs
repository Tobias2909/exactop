//! Where the time of one reading goes.
use exactop::{
    Paths, cgroup, cpu, disk,
    gpu::Nvml,
    mem::MemInfo,
    sample::Sampler,
    sensors::{self, Gauges},
};
use std::time::Instant;

fn main() {
    let paths = Paths::default();
    let nvml = Nvml::load();
    let mut sampler = Sampler::new(paths.clone());
    sampler.take();
    let mut gauges = Gauges::default();
    let time = |name: &str, f: &mut dyn FnMut()| {
        let mut all: Vec<f64> = (0..15)
            .map(|_| {
                let start = Instant::now();
                f();
                start.elapsed().as_secs_f64() * 1e3
            })
            .collect();
        all.sort_by(f64::total_cmp);
        println!("{name:14} median {:6.2} ms   worst {:6.2} ms", all[7], all[14]);
    };
    let mut groups = cgroup::tree(&paths);
    time("group tree", &mut || groups = cgroup::tree(&paths));
    time("meminfo", &mut || _ = MemInfo::read(&paths));
    time("group memory", &mut || cgroup::read_memory(&paths, &mut groups));
    time("group cpu", &mut || cgroup::read_cpu(&paths, &mut groups));
    time("group io", &mut || cgroup::read_io(&paths, &mut groups));
    time("cpu threads", &mut || drop(cpu::read(&paths)));
    time("disks", &mut || drop(disk::read(&paths, &mut gauges)));
    time("mounts", &mut || drop(disk::mounts(&paths)));
    time("sensors", &mut || drop(sensors::read(&paths, &mut gauges)));
    time("gpu", &mut || drop(nvml.as_ref().map(Nvml::read)));
    time("everything", &mut || drop(sampler.take()));
    // First number of schedstat: nanoseconds on a processor.
    let used =
        || std::fs::read_to_string("/proc/thread-self/schedstat").unwrap().split(' ').next().unwrap().parse::<f64>().unwrap();
    let start = used();
    (0..20).for_each(|_| drop(sampler.take()));
    println!("processor time of one reading {:.1} ms", (used() - start) / 20.0 / 1e6);
}
