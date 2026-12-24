//! The last 15 minutes of each loaded model, in memory only: what the page draws live.
use crate::{app::App, util};
use dash_types::*;
use std::collections::VecDeque;

const KEPT_S: f64 = 900.0;
/// How far back a finished wait still counts.
const WAITS_S: f64 = 300.0;

struct Point {
    t: f64,
    tps: f64,
    queued: u32,
    /// 0 idle, 1 reading, 2 writing.
    slots: Vec<u8>,
}

#[derive(Default)]
pub struct Recent {
    points: VecDeque<Point>,
    waiting_since: Option<f64>,
    /// Times when calls had to queue: when it ended, and how long it was.
    waits: VecDeque<(f64, f64)>,
    /// Tokens drafted and accepted, from the calls seen since the model was loaded.
    pub drafted: (u64, u64),
}

impl Recent {
    /// Takes in a reading, once.
    pub fn add(&mut self, s: &Stats) {
        if !s.slots_ok || self.points.back().is_some_and(|p| p.t >= s.read_at) {
            return;
        }
        let code = |s: &Slot| match s.phase {
            SlotPhase::Idle => 0,
            SlotPhase::Reading => 1,
            SlotPhase::Writing => 2,
        };
        self.points.push_back(Point {
            t: s.read_at,
            tps: s.tps_live,
            queued: s.deferred,
            slots: s.slots.iter().map(code).collect(),
        });
        while self
            .points
            .front()
            .is_some_and(|p| s.read_at - p.t > KEPT_S)
        {
            self.points.pop_front();
        }
    }

    pub fn queued(&mut self, waiting: u32, now: f64) {
        if waiting > 0 {
            self.waiting_since.get_or_insert(now);
        } else if let Some(since) = self.waiting_since.take() {
            self.waits.push_back((now, now - since));
        }
        while self.waits.front().is_some_and(|w| now - w.0 > WAITS_S) {
            self.waits.pop_front();
        }
    }

    pub fn waits(&self, now: f64) -> Waits {
        let ended = self.waits.iter().filter(|w| now - w.0 <= WAITS_S);
        Waits {
            count: ended.clone().count() as u32,
            longest: util::round(ended.map(|w| w.1).fold(0.0, f64::max), 1),
            now: self
                .waiting_since
                .map(|t| util::round((now - t).max(0.0), 1)),
        }
    }

    fn view(&self, now: f64) -> LiveModel {
        let points = self.points.iter().filter(|p| now - p.t <= KEPT_S);
        let mut out = LiveModel::default();
        let width = points.clone().map(|p| p.slots.len()).max().unwrap_or(0);
        out.slots = vec![vec![]; width];
        for p in points {
            out.t.push(util::round(p.t, 1));
            out.tps.push(p.tps);
            out.queued.push(p.queued);
            for (i, line) in out.slots.iter_mut().enumerate() {
                line.push(p.slots.get(i).copied().unwrap_or(0));
            }
        }
        out
    }
}

impl App {
    pub fn live_history(&self) -> LiveHistory {
        let now = util::now();
        let l = self.live();
        let loaded = l.models.iter().filter(|m| m.status == "loaded");
        LiveHistory {
            ok: true,
            now,
            seconds: KEPT_S as u32,
            models: loaded
                .filter_map(|m| Some((m.id.clone(), l.recent.get(&m.id)?.view(now))))
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stats(at: f64, phases: &[SlotPhase]) -> Stats {
        let slot = |p: &SlotPhase| Slot {
            phase: *p,
            ..Slot::default()
        };
        Stats {
            slots: phases.iter().map(slot).collect(),
            slots_ok: true,
            tps_live: at,
            read_at: at,
            ..Stats::default()
        }
    }

    #[test]
    fn a_reading_counts_once_and_old_ones_go() {
        use SlotPhase::*;
        let mut r = Recent::default();
        r.add(&stats(1.0, &[Idle]));
        r.add(&stats(500.0, &[Reading]));
        r.add(&stats(500.0, &[Reading]));
        r.add(&stats(950.0, &[Writing, Reading]));
        let v = r.view(950.0);
        assert_eq!(v.t, [500.0, 950.0]);
        assert_eq!(v.slots, [[1, 2], [0, 1]]);
        // A failed reading leaves the old figures in place; they are not a new reading.
        let failed = Stats {
            slots_ok: false,
            ..stats(951.0, &[Idle])
        };
        r.add(&failed);
        assert_eq!(r.view(951.0).t.len(), 2);
        assert_eq!(r.view(1400.5).t, [950.0]);
    }

    #[test]
    fn waits_are_timed_and_forgotten() {
        let mut r = Recent::default();
        r.queued(0, 9.0);
        r.queued(2, 10.0);
        r.queued(1, 12.0);
        assert_eq!(r.waits(13.5).now, Some(3.5));
        assert_eq!(r.waits(13.5).count, 0);
        r.queued(0, 14.0);
        r.queued(1, 20.0);
        r.queued(0, 21.0);
        let w = r.waits(25.0);
        assert_eq!((w.count, w.longest, w.now), (2, 4.0, None));
        let w = r.waits(315.0);
        assert_eq!((w.count, w.longest), (1, 1.0));
        assert_eq!(r.waits(400.0), Waits::default());
    }
}
