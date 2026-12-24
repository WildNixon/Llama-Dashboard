//! The last 15 minutes as the page draws them: stretches of waiting, reading and writing.
use dash_types::*;

/// A stretch of time in which something held.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spell {
    pub from: f64,
    pub to: f64,
}

/// Readings further apart than this have a hole between them, for example while the program was closed.
const HOLE_S: f64 = 10.0;

/// The stretches after `start` in which `want` held at the readings `t`.
pub fn spells(t: &[f64], start: f64, want: impl Fn(usize) -> bool) -> Vec<Spell> {
    let mut out: Vec<Spell> = Vec::new();
    let mut open = false;
    for (i, &at) in t.iter().enumerate() {
        // The last reading before a hole, or before now, stands for one second.
        let next = t.get(i + 1).filter(|n| **n - at <= HOLE_S).copied();
        let to = next.unwrap_or(at + 1.0);
        if to <= at {
            continue; // two readings of one moment: the later one stands for it
        }
        let on = want(i) && to > start;
        if on {
            match out.last_mut() {
                Some(s) if open => s.to = to,
                _ => out.push(Spell {
                    from: at.max(start),
                    to,
                }),
            }
        }
        open = on && next.is_some();
    }
    out
}

/// What the model did at a reading at which it put nothing out.
pub fn silent(m: &LiveModel, i: usize) -> Option<&'static str> {
    if m.tps.get(i).is_some_and(|t| *t >= 0.005) {
        return None;
    }
    let any = |code: u8| m.slots.iter().any(|s| s.get(i) == Some(&code));
    Some(if any(2) {
        "no output yet"
    } else if any(1) {
        "reading its prompt"
    } else {
        "idle"
    })
}

/// Share of the readings after `start` in which a slot worked.
pub fn busy(m: &LiveModel, start: f64) -> Option<f64> {
    let codes = m.slots.iter().flat_map(|codes| m.t.iter().zip(codes));
    let (mut on, mut all) = (0_u32, 0_u32);
    for (_, code) in codes.filter(|(t, _)| **t >= start) {
        all += 1;
        on += u32::from(*code > 0);
    }
    (all > 0).then(|| f64::from(on) / f64::from(all))
}

/// The writing speed in the shape that the charts take. An empty `only` means every model.
pub fn as_history(live: &LiveHistory, only: &str, seconds: f64) -> History {
    let from = live.now - seconds;
    let series = live
        .models
        .iter()
        .filter(|(id, _)| only.is_empty() || *id == only)
        .map(|(id, m)| Series {
            name: "tps".into(),
            model: Some(id.clone()),
            unit: "tok/s".into(),
            points: m
                .t
                .iter()
                .zip(&m.tps)
                .filter(|(t, _)| **t >= from)
                .map(|(t, v)| Point { t: *t, v: Some(*v) })
                .collect(),
        })
        .filter(|s| !s.points.is_empty())
        .collect();
    History {
        ok: true,
        from,
        to: live.now,
        bucket_s: HOLE_S / 2.0,
        series,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spells_join_neighbours_and_stop_at_holes() {
        let t = [0.0, 2.0, 4.0, 6.0, 100.0, 102.0];
        let on = [true, true, false, true, true, false];
        let s = |from, to| Spell { from, to };
        assert_eq!(
            spells(&t, 0.0, |i| on[i]),
            [s(0.0, 4.0), s(6.0, 7.0), s(100.0, 102.0)]
        );
        assert_eq!(spells(&t, 3.0, |i| on[i])[0], s(3.0, 4.0));
        assert!(spells(&[], 0.0, |_| true).is_empty());
        // The same time twice, or a clock set back, makes no stretch of no or less than no length.
        let t = [0.0, 2.0, 2.0, 1.5, 4.0];
        assert_eq!(spells(&t, 0.0, |_| true), [s(0.0, 5.0)]);
        assert_eq!(spells(&t, 0.0, |i| i == 1), []);
    }

    #[test]
    fn a_second_without_output_says_why() {
        let m = LiveModel {
            t: vec![1.0, 2.0, 3.0, 4.0],
            tps: vec![0.0, 0.0, 0.0, 9.0],
            queued: vec![0; 4],
            slots: vec![vec![0, 1, 1, 2], vec![0, 0, 2, 2]],
        };
        assert_eq!(silent(&m, 0), Some("idle"));
        assert_eq!(silent(&m, 1), Some("reading its prompt"));
        assert_eq!(silent(&m, 2), Some("no output yet"));
        assert_eq!(silent(&m, 3), None);
        assert_eq!(busy(&m, 2.0), Some(5.0 / 6.0));
        assert_eq!(busy(&m, 9.0), None);
    }
}
