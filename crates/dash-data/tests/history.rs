mod common;
#[path = "common/folder.rs"]
mod folder;
use common::*;
use dash_data::store::*;
use dash_types::*;
use folder::Folder;
use std::time::Instant;

fn query(metric: &str, from: f64, to: f64, points: u32) -> HistoryQuery {
    HistoryQuery {
        metric: metric.into(),
        from,
        to,
        points,
        ..Default::default()
    }
}
fn sample(ts: f64, tps: Option<f64>) -> Sample {
    let m = ModelSample {
        model: "m".into(),
        tps,
        ctx_used: Some(100),
        n_ctx: Some(8192),
        spill_mib: Some(0.0),
        ..Default::default()
    };
    Sample {
        ts,
        gpu_util: Some(50.0),
        vram_mib: Some(8000.0),
        models: vec![m],
        ..Default::default()
    }
}
fn values(h: &History) -> Vec<Option<f64>> {
    assert_eq!(
        h.series.len(),
        1,
        "{:?}",
        h.series.iter().map(|s| &s.model).collect::<Vec<_>>()
    );
    h.series[0].points.iter().map(|p| p.v).collect()
}

#[test]
fn a_gap_is_null_and_a_zero_is_a_zero() {
    let dir = Folder::new();
    let mut s = dir.store();
    for i in (0..60).filter(|i| !(20..40).contains(i)) {
        s.add_sample(&sample(T0 + f64::from(i), None)).unwrap();
    }
    let h = s.history(&query("spill", T0, T0 + 60.0, 6)).unwrap();
    assert_eq!(
        values(&h),
        [Some(0.0), Some(0.0), None, None, Some(0.0), Some(0.0)]
    );
    assert_eq!(
        (
            h.bucket_s,
            h.series[0].points[1].t,
            h.series[0].unit.as_str()
        ),
        (10.0, T0 + 10.0, "MiB")
    );
    // Speed was never known, so there is no line; asked for by name, it is one gap.
    assert!(
        s.history(&query("tps", T0, T0 + 60.0, 6))
            .unwrap()
            .series
            .is_empty()
    );
    let asked = HistoryQuery {
        model: Some("m".into()),
        ..query("tps", T0, T0 + 60.0, 6)
    };
    assert_eq!(values(&s.history(&asked).unwrap()), [None; 6]);
}

#[test]
fn gaps_survive_being_folded_into_minutes() {
    let dir = Folder::new();
    let mut s = dir.store();
    for i in (0..1200).filter(|i| !(300..600).contains(i)) {
        s.add_sample(&sample(
            T0 + f64::from(i),
            Some(if i < 300 { 0.0 } else { 40.0 }),
        ))
        .unwrap();
    }
    let want = [Some(50.0), None, Some(50.0), Some(50.0)];
    assert_eq!(
        values(&s.history(&query("gpu_util", T0, T0 + 1200.0, 4)).unwrap()),
        want
    );
    // 0 means "not writing", which is no speed.
    let want = [None, None, Some(40.0), Some(40.0)];
    assert_eq!(
        values(&s.history(&query("tps", T0, T0 + 1200.0, 4)).unwrap()),
        want
    );
}

#[test]
fn percentiles_are_exact_over_the_calls_of_the_bucket() {
    let dir = Folder::new();
    let mut s = dir.store();
    for i in 1..=20 {
        s.add_call(
            &Call {
                ttft_ms: Some(f64::from(i * i)),
                ..call("m", T0 + f64::from(i), f64::from(i))
            },
            None,
        )
        .unwrap();
    }
    s.add_call(
        &Call {
            ttft_ms: None,
            status: CallStatus::Rejected,
            gen_tps: None,
            ..call("m", T0 + 90.0, 1.0)
        },
        None,
    )
    .unwrap();
    let at = |m: &str| values(&s.history(&query(m, T0, T0 + 180.0, 3)).unwrap());
    assert_eq!(at("ttft_p50"), [Some(100.0), None, None]);
    assert_eq!(at("ttft_p95"), [Some(361.0), None, None]);
    assert_eq!(at("tps"), [Some(10.0), None, None]);
    assert_eq!(at("prompt_tps"), [Some(1000.0), None, None]);
    assert_eq!(at("calls"), [Some(20.0), Some(1.0), None]);
}

#[test]
fn a_finished_call_replaces_the_live_speed_of_its_bucket() {
    let dir = Folder::new();
    let mut s = dir.store();
    for i in 0..20 {
        s.add_sample(&sample(T0 + f64::from(i), Some(30.0)))
            .unwrap();
    }
    s.add_call(&call("m", T0 + 15.0, 50.0), None).unwrap();
    assert_eq!(
        values(&s.history(&query("tps", T0, T0 + 20.0, 2)).unwrap()),
        [Some(30.0), Some(50.0)]
    );
}

#[test]
fn history_can_be_asked_for_one_run_or_model() {
    let dir = Folder::new();
    let mut s = dir.store();
    for i in 0..120 {
        let mut x = sample(T0 + f64::from(i), Some(30.0));
        x.run_id = (i >= 60).then_some(5);
        x.models.push(ModelSample {
            model: "other".into(),
            tps: Some(99.0),
            vram_mib: Some(700.0),
            ..Default::default()
        });
        s.add_sample(&x).unwrap();
    }
    let run = HistoryQuery {
        run: Some(5),
        ..query("gpu_util", T0, T0 + 120.0, 2)
    };
    assert_eq!(values(&s.history(&run).unwrap()), [None, Some(50.0)]);
    let one = HistoryQuery {
        model: Some("other".into()),
        ..query("vram", T0, T0 + 120.0, 2)
    };
    assert_eq!(values(&s.history(&one).unwrap()), [Some(700.0); 2]);
    assert_eq!(
        s.history(&query("tps", T0, T0 + 120.0, 2))
            .unwrap()
            .series
            .len(),
        2
    );
}

#[test]
fn minutes_left_open_by_a_crash_are_not_lost() {
    let dir = Folder::new();
    let mut s = dir.store();
    for i in 0..90 {
        s.add_sample(&sample(T0 + f64::from(i), Some(40.0)))
            .unwrap();
    }
    drop(s);
    let mut s = dir.store();
    // The rest of the same minute, then hours later.
    for i in (90..120).chain([7200]) {
        s.add_sample(&sample(T0 + f64::from(i), Some(80.0)))
            .unwrap();
    }
    let h = s.history(&query("tps", T0, T0 + 7260.0, 121)).unwrap();
    let v = values(&h);
    assert_eq!(
        (v[0], v[1], v[2], v[120]),
        (Some(40.0), Some(60.0), None, Some(80.0))
    );
}

#[test]
fn old_readings_stay_as_minutes_after_the_raw_ones_go() {
    let dir = Folder::new();
    let mut s = dir.store();
    for i in 0..120 {
        s.add_sample(&sample(T0 + f64::from(i), Some(40.0)))
            .unwrap();
    }
    let later = T0 + 49.0 * 3600.0;
    for i in 0..61 {
        s.add_sample(&sample(later + f64::from(i), Some(40.0)))
            .unwrap();
    }
    let db = rusqlite::Connection::open(dir.file("dash.db")).unwrap();
    let raw: i64 = db
        .query_row("SELECT count(*) FROM samples", [], |r| r.get(0))
        .unwrap();
    assert_eq!(raw, 61, "older than 48 hours is gone");
    // A fine look at an old time is answered in minutes, not with false gaps.
    let h = s.history(&query("tps", T0, T0 + 120.0, 60)).unwrap();
    assert_eq!((h.bucket_s, values(&h)), (60.0, vec![Some(40.0); 2]));
}

#[test]
fn a_wrong_question_says_what_to_ask() {
    let dir = Folder::new();
    let s = dir.store();
    assert!(
        s.history(&query("speed", T0, T0 + 1.0, 1))
            .unwrap_err()
            .to_string()
            .contains("ttft_p95")
    );
    assert!(s.history(&query("tps", T0, T0, 1)).is_err());
    assert!(s.history(&query("tps", T0, f64::NAN, 1)).is_err());
    let card = s.history(&query("vram", T0, T0 + 3000.0, 0)).unwrap();
    assert_eq!(values(&card), vec![None; 300]);
}

/// A day of one-second readings of two models, plus a call a minute.
#[test]
fn a_day_of_readings_is_read_in_under_100_ms() {
    let dir = Folder::new();
    let s = filled(&dir, 1);
    let day = (T0, T0 + 86_400.0);
    let mut slowest = std::time::Duration::ZERO;
    for metric in [
        "tps", "ttft_p95", "vram", "spill", "gpu_util", "ctx_used", "calls",
    ] {
        let start = Instant::now();
        let h = s.history(&query(metric, day.0, day.1, 300)).unwrap();
        slowest = slowest.max(start.elapsed());
        let gaps = h.series[0].points.iter().filter(|p| p.v.is_none()).count();
        assert!(
            !h.series.is_empty() && gaps <= 1,
            "{metric} has {gaps} gaps"
        );
    }
    println!("slowest of a day: {slowest:?}");
    assert!(slowest.as_millis() < 100, "{slowest:?}");
}

/// Run with `cargo test --release -p dash-data --test history -- --ignored --nocapture`.
#[test]
#[ignore = "measures a 90-day database; about five minutes"]
fn ninety_days_stay_small_and_fast() {
    let dir = Folder::new();
    let start = Instant::now();
    let mut s = filled(&dir, 90);
    println!("written in {:?}", start.elapsed());
    let end = T0 + 90.0 * 86_400.0;
    let start = Instant::now();
    for i in 0..600 {
        s.add_sample(&busy_sample(end + f64::from(i))).unwrap();
    }
    println!("one reading stored: {:?}", start.elapsed() / 600);
    let size = |name: &str| std::fs::metadata(dir.file(name)).map_or(0, |m| m.len()) as f64 / 1e6;
    println!(
        "size: {:.1} MB, write-ahead file {:.1} MB",
        size("dash.db"),
        size("dash.db-wal")
    );
    for (name, span, points) in [
        ("1 hour", 3600.0, 300),
        ("1 day", 86_400.0, 300),
        ("1 day, 5,000 points", 86_400.0, 5000),
        ("90 days", 90.0 * 86_400.0, 300),
    ] {
        for metric in ["tps", "ttft_p95", "vram", "ctx_used"] {
            let start = Instant::now();
            s.history(&query(metric, end - span, end, points)).unwrap();
            println!("{name}, {metric}: {:?}", start.elapsed());
        }
    }
    let start = Instant::now();
    s.calls(&CallFilter {
        n: 200,
        project: Some("nobody".into()),
        ..Default::default()
    })
    .unwrap();
    println!("calls, a filter that matches none: {:?}", start.elapsed());
    let start = Instant::now();
    s.delete_older_than(T0 + 86_400.0).unwrap();
    println!("a day deleted: {:?}", start.elapsed());
    assert!(size("dash.db") < 150.0);
}

fn busy_sample(ts: f64) -> Sample {
    let wave = (ts / 700.0).sin();
    let m = |name: &str, tps: f64| ModelSample {
        model: name.into(),
        tps: Some(tps + wave),
        ctx_used: Some((8000.0 + 4000.0 * wave) as u64),
        n_ctx: Some(16384),
        spill_mib: Some(100.5 + wave),
        vram_mib: Some(7000.25 + wave),
        limit_pct: Some(65.5 + wave),
    };
    Sample {
        ts,
        run_id: Some(1),
        gpu_util: Some(90.0),
        gpu_temp: Some(70.0),
        vram_mib: Some(9000.0 + wave),
        models: vec![
            m("MN-12B-Mag-Mell-R1-Q4_K_M", 78.0),
            m("gemma-4-E2B-it-Q4_K_M", 120.0),
        ],
    }
}

/// Written through the store's own calls, one second at a time.
fn filled(dir: &Folder, days: u32) -> Store {
    let mut s = dir.store();
    let seconds = days * 86_400;
    let mut batch = Vec::new();
    for i in 0..seconds {
        let ts = T0 + f64::from(i);
        s.add_sample(&busy_sample(ts)).unwrap();
        if i % 60 == 30 {
            batch.push((
                call("MN-12B-Mag-Mell-R1-Q4_K_M", ts, 78.0),
                LogKey {
                    file: "f".into(),
                    offset: u64::from(i),
                },
            ));
        }
        if batch.len() == 1000 || i + 1 == seconds {
            s.commit_calls(&batch, "place", "x").unwrap();
            batch.clear();
        }
    }
    s
}
