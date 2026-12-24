//! Chart arithmetic: clean ticks, and lines that break where there is no reading.
use dash_types::Point;

/// Steps of 1, 2, 2.5 or 5 times a power of ten, from zero to at least `max`.
pub fn ticks(max: f64, about: usize) -> Vec<f64> {
    let max = if max.is_finite() && max > 0.0 {
        max
    } else {
        1.0
    };
    let raw = max / about.max(1) as f64;
    let power = 10f64.powf(raw.log10().floor());
    let step = [1.0, 2.0, 2.5, 5.0, 10.0]
        .into_iter()
        .map(|m| m * power)
        .find(|s| *s >= raw * 0.999)
        .unwrap_or(raw);
    let n = (max / step - 1e-9).ceil() as usize;
    (0..=n).map(|i| i as f64 * step).collect()
}

/// Seconds between time ticks: a step people count in.
pub fn time_step(span: f64, about: usize) -> f64 {
    const STEPS: [f64; 15] = [
        10.0, 30.0, 60.0, 120.0, 300.0, 600.0, 900.0, 1800.0, 3600.0, 7200.0, 10800.0, 21600.0,
        43200.0, 86400.0, 172800.0,
    ];
    let raw = span / about.max(1) as f64;
    STEPS
        .into_iter()
        .find(|s| *s >= raw)
        .unwrap_or((raw / 86400.0).ceil() * 86400.0)
}

/// Runs of points with a reading. A null, or a hole of more than two buckets, ends one.
pub fn pieces(points: &[Point], bucket: f64) -> Vec<Vec<(f64, f64)>> {
    let mut out: Vec<Vec<(f64, f64)>> = Vec::new();
    let mut last: Option<f64> = None;
    for p in points {
        let Some(v) = p.v.filter(|v| v.is_finite()) else {
            last = None;
            continue;
        };
        let joined = last.is_some_and(|t| bucket <= 0.0 || p.t - t <= bucket * 2.0);
        match out.last_mut() {
            Some(piece) if joined => piece.push((p.t, v)),
            _ => out.push(vec![(p.t, v)]),
        }
        last = Some(p.t);
    }
    out
}

/// The point nearest to a time, from points in time order.
pub fn nearest(times: &[f64], t: f64) -> Option<usize> {
    let after = times.partition_point(|x| *x < t);
    let near = [after.checked_sub(1), Some(after)]
        .into_iter()
        .flatten()
        .filter(|i| *i < times.len());
    near.min_by(|a, b| (times[*a] - t).abs().total_cmp(&(times[*b] - t).abs()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(t: f64, v: Option<f64>) -> Point {
        Point { t, v }
    }

    #[test]
    fn a_missing_reading_breaks_the_line() {
        let points = [
            p(0.0, Some(1.0)),
            p(10.0, Some(2.0)),
            p(20.0, None),
            p(30.0, Some(0.0)),
            p(40.0, Some(3.0)),
        ];
        assert_eq!(
            pieces(&points, 10.0),
            [
                vec![(0.0, 1.0), (10.0, 2.0)],
                vec![(30.0, 0.0), (40.0, 3.0)]
            ]
        );
    }

    #[test]
    fn a_hole_in_the_times_breaks_the_line_too() {
        let points = [p(0.0, Some(1.0)), p(100.0, Some(2.0))];
        assert_eq!(pieces(&points, 10.0).len(), 2);
        assert!(pieces(&[p(0.0, None)], 10.0).is_empty());
    }

    #[test]
    fn ticks_are_clean_and_cover_the_data() {
        assert_eq!(ticks(47.0, 4), [0.0, 20.0, 40.0, 60.0]);
        assert_eq!(ticks(100.0, 4), [0.0, 25.0, 50.0, 75.0, 100.0]);
        assert_eq!(ticks(0.0, 4).last(), Some(&1.0));
        assert!(ticks(10240.0, 4).last().unwrap() >= &10240.0);
        assert_eq!(time_step(3600.0, 6), 600.0);
        assert_eq!(time_step(86400.0, 6), 21600.0);
    }

    #[test]
    fn nearest_point_to_the_pointer() {
        let t = [0.0, 10.0, 20.0];
        assert_eq!(nearest(&t, 14.0), Some(1));
        assert_eq!(nearest(&t, 99.0), Some(2));
        assert_eq!(nearest(&t, -5.0), Some(0));
        assert_eq!(nearest(&[], 1.0), None);
    }
}
