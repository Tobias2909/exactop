//! The last minutes, for the graphs.
use crate::frame::{Frame, Rate};
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

/// One app at one moment.
#[derive(Clone, Copy, Debug, Default)]
pub struct AppPoint {
    /// Percent of all threads.
    pub cpu: f64,
    pub used: f64,
    pub gpu: f64,
    /// Bytes per second on all disks.
    pub traffic: f64,
}

#[derive(Debug, Default)]
pub struct Point {
    pub cpu: f64,
    pub gpu: f64,
    pub disks: HashMap<String, Rate>,
    pub apps: HashMap<String, AppPoint>,
}

/// Points are shared, so that a frozen copy costs almost nothing.
#[derive(Clone, Debug, Default)]
pub struct History {
    points: VecDeque<Arc<Point>>,
}

impl History {
    /// Enough for a graph over the whole width of a large terminal.
    const LENGTH: usize = 450;

    pub fn add(&mut self, frame: &Frame) {
        let threads = frame.cpu.threads().max(1) as f64;
        let app = |a: &crate::frame::App| AppPoint {
            cpu: 100.0 * a.cpu / threads,
            used: a.used as f64,
            gpu: a.gpu,
            traffic: a.traffic().map_or(0.0, Rate::sum),
        };
        self.points.push_back(Arc::new(Point {
            cpu: 100.0 * frame.cpu.busy / threads,
            gpu: frame.gpus.first().and_then(|g| g.percent).map_or(0.0, f64::from),
            disks: frame.disks.iter().filter_map(|d| Some((d.name.clone(), d.rate?))).collect(),
            apps: frame.apps.iter().map(|a| (a.key.clone(), app(a))).collect(),
        }));
        if self.points.len() > Self::LENGTH {
            self.points.pop_front();
        }
    }

    pub fn len(&self) -> usize {
        self.points.len()
    }

    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    /// The newest `count` values, oldest first.
    pub fn last(&self, count: i32, value: impl Fn(&Point) -> f64) -> Vec<f64> {
        let skip = self.points.len().saturating_sub(count.max(0) as usize);
        self.points.iter().skip(skip).map(|p| value(p)).collect()
    }

    pub fn app(&self, key: &str, count: i32, value: fn(&AppPoint) -> f64) -> Vec<f64> {
        self.last(count, |p| p.apps.get(key).map_or(0.0, value))
    }
}
