//! The last minutes, for the graphs.
use crate::frame::{Frame, Rate};
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::Duration;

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
    /// How long the reading covers.
    pub seconds: f64,
    pub cpu: f64,
    pub gpu: f64,
    pub disks: HashMap<String, Rate>,
    /// All connections together.
    pub net: Rate,
    pub apps: HashMap<String, AppPoint>,
}

/// Points are shared, so that a frozen copy costs almost nothing.
#[derive(Clone, Debug, Default)]
pub struct History {
    points: VecDeque<Arc<Point>>,
    /// Seconds for each column of a graph: the refresh of the newest reading.
    column: f64,
}

/// Readings are laid out in parts of a column. Small delays disappear in the rounding.
const PARTS: i64 = 20;

impl History {
    /// Enough for a graph over the whole width of a large terminal.
    const LENGTH: usize = 450;

    pub fn add(&mut self, frame: &Frame, every: Duration) {
        self.column = every.as_secs_f64();
        let threads = frame.cpu.threads().max(1) as f64;
        let app = |a: &crate::frame::App| AppPoint {
            cpu: 100.0 * a.cpu / threads,
            used: a.used as f64,
            gpu: a.gpu,
            traffic: a.traffic().map_or(0.0, Rate::sum),
        };
        self.points.push_back(Arc::new(Point {
            seconds: frame.seconds,
            cpu: 100.0 * frame.cpu.busy / threads,
            gpu: frame.gpus.first().and_then(|g| g.percent).map_or(0.0, f64::from),
            disks: frame.disks.iter().filter_map(|d| Some((d.name.clone(), d.rate?))).collect(),
            net: frame.net.iter().filter_map(|n| n.rate).fold(Rate::default(), Rate::plus),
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

    fn parts(&self, point: &Point) -> i64 {
        ((point.seconds / self.column * PARTS as f64).round() as i64).max(1)
    }

    /// How many seconds a graph with up to `count` columns shows.
    pub fn seconds(&self, count: i32) -> f64 {
        let parts: i64 = self.points.iter().map(|p| self.parts(p)).sum();
        let columns = ((parts + PARTS / 2) / PARTS).max(i64::from(!self.is_empty()));
        columns.min(i64::from(count.max(0))) as f64 * self.column
    }

    /// The newest `count` columns, oldest first. Readings from before the refresh was changed
    /// fill several columns or share one, so that the time runs evenly.
    pub fn last(&self, count: i32, value: impl Fn(&Point) -> f64) -> Vec<f64> {
        let count = count.max(0) as usize;
        let mut columns = Vec::with_capacity(count);
        let (mut sum, mut filled) = (0.0, 0);
        for point in self.points.iter().rev() {
            if columns.len() == count {
                break;
            }
            let (value, mut left) = (value(point), self.parts(point));
            while left > 0 && columns.len() < count {
                let take = left.min(PARTS - filled);
                sum += value * take as f64;
                filled += take;
                left -= take;
                if filled == PARTS {
                    columns.push(sum / PARTS as f64);
                    (sum, filled) = (0.0, 0);
                }
            }
        }
        if columns.len() < count && (filled >= PARTS / 2 || columns.is_empty() && filled > 0) {
            columns.push(sum / filled as f64);
        }
        columns.reverse();
        columns
    }

    pub fn app(&self, key: &str, count: i32, value: fn(&AppPoint) -> f64) -> Vec<f64> {
        self.last(count, |p| p.apps.get(key).map_or(0.0, value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A history of readings: how long each one covers and its load.
    fn history(readings: &[(f64, f64)], every: f64) -> History {
        let mut history = History::default();
        for (seconds, cpu) in readings {
            let mut frame = Frame { seconds: *seconds, ..Frame::default() };
            frame.cpu.busy = cpu / 100.0;
            history.add(&frame, Duration::from_secs_f64(every));
        }
        history
    }

    fn cpu(history: &History, count: i32) -> Vec<i64> {
        history.last(count, |p| p.cpu).into_iter().map(|v| v.round() as i64).collect()
    }

    #[test]
    fn small_delays_do_not_move_anything() {
        let h = history(&[(0.25, 7.0), (1.004, 10.0), (0.997, 20.0), (1.01, 30.0)], 1.0);
        assert_eq!((cpu(&h, 9), h.seconds(9)), (vec![10, 20, 30], 3.0));
        assert_eq!((cpu(&h, 2), h.seconds(2)), (vec![20, 30], 2.0));
        assert_eq!(cpu(&history(&[(0.25, 7.0)], 1.0), 9), [7]);
        assert_eq!(cpu(&History::default(), 9), [0; 0]);
    }

    #[test]
    fn a_new_refresh_keeps_the_time_even() {
        // From 5 s to 1 s: one old reading fills five columns.
        let h = history(&[(5.0, 40.0), (1.0, 10.0), (1.0, 20.0)], 1.0);
        assert_eq!((cpu(&h, 99), h.seconds(99)), (vec![40, 40, 40, 40, 40, 10, 20], 7.0));
        // From 1 s to 2 s: two old readings share a column.
        let h = history(&[(1.0, 10.0), (1.0, 30.0), (1.0, 50.0), (1.0, 70.0), (2.0, 5.0)], 2.0);
        assert_eq!((cpu(&h, 99), h.seconds(99)), (vec![20, 60, 5], 6.0));
        // From 5 s to 2 s: a column with half of each.
        let h = history(&[(5.0, 10.0), (5.0, 30.0), (2.0, 90.0)], 2.0);
        assert_eq!((cpu(&h, 99), h.seconds(99)), (vec![10, 10, 20, 30, 30, 90], 12.0));
    }
}
