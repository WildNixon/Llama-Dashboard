//! A call that broke off is counted, and its token counts are in no number.
mod common;
#[path = "common/folder.rs"]
mod folder;
use common::*;
use dash_data::{
    findings::{Facts, findings},
    store::*,
};
use dash_types::*;
use folder::Folder;

fn broken(ts: f64) -> Call {
    Call {
        status: CallStatus::Cancelled,
        tokens_known: false,
        prompt_tokens: 0,
        reused_tokens: 0,
        out_tokens: 0,
        ttft_ms: Some(9e6),
        ..call("m", ts, 1.0)
    }
}

fn night(s: &mut Store, broken_calls: u32) -> i64 {
    let id = s
        .start_run(&Run {
            project: "novel".into(),
            started: T0,
            ..Run::default()
        })
        .unwrap();
    let good = (0..6).map(|i| call("m", T0 + f64::from(i), 50.0));
    for c in good.chain((0..broken_calls).map(|i| broken(T0 + 10.0 + f64::from(i)))) {
        let c = Call {
            run_id: Some(id),
            ..c
        };
        s.add_call(&c, None).unwrap();
    }
    s.end_run(id, RunStatus::Finished, T0 + 60.0).unwrap();
    id
}

#[test]
fn sums_averages_compare_and_report() {
    let dir = Folder::new();
    let mut s = dir.store();
    let (whole, cut) = (night(&mut s, 0), night(&mut s, 7));
    let (a, b) = (s.run(whole).unwrap().unwrap(), s.run(cut).unwrap().unwrap());
    let numbers = |r: &RunSummary| {
        (
            (r.prompt_tokens, r.reused_tokens, r.out_tokens),
            (r.tps_p50, r.ttft_p50_ms, r.ttft_p95_ms),
        )
    };
    assert_eq!(numbers(&a.summary), numbers(&b.summary));
    assert_eq!((a.summary.unknown_tokens, b.summary.unknown_tokens), (0, 7));
    assert_eq!((b.summary.calls, b.summary.cancelled), (13, 7));
    assert!(b.summary.slowest.iter().all(|c| c.tokens_known));

    let c = s.compare(whole, cut).unwrap();
    let said = |n: &&String| n.contains("broke off");
    assert_eq!(c.notes.iter().filter(said).count(), 1, "{:?}", c.notes);
    let html = |r: &Run| dash_data::report::html(r, &History::default());
    assert!(html(&b).contains("not known for 7 calls"));
    assert!(!html(&a).contains("not known"));

    let first = s
        .history(&HistoryQuery {
            metric: "ttft_p95".into(),
            from: T0,
            to: T0 + 60.0,
            points: 1,
            ..HistoryQuery::default()
        })
        .unwrap();
    let most = first.series[0].points.iter().filter_map(|p| p.v);
    assert_eq!(most.fold(0.0, f64::max), 1000.0);
}

#[test]
fn findings_do_not_use_them() {
    // Ten calls are needed to judge reuse; three of these say nothing about it.
    let mut calls: Vec<Call> = (0..7)
        .map(|i| Call {
            prompt_tokens: 5000,
            reused_tokens: 0,
            prompt_s: 5.0,
            ..call("m", T0 + f64::from(i) * 20.0, 50.0)
        })
        .collect();
    calls.extend((0..3).map(|i| broken(T0 + 200.0 + f64::from(i))));
    let facts = Facts {
        calls: &calls,
        ..Facts::default()
    };
    assert_eq!(findings(&facts), []);
}

/// The table as the first version made it, with a call that was stored as 0 tokens.
#[test]
fn a_file_of_the_first_version_still_opens() {
    let dir = Folder::new();
    let mut s = dir.store();
    for c in [
        call("m", T0, 50.0),
        broken(T0 + 1.0),
        Call {
            reason: Some("the client went away while the call waited".into()),
            ..broken(T0 + 2.0)
        },
    ] {
        s.add_call(&c, None).unwrap();
    }
    drop(s);
    let db = rusqlite::Connection::open(dir.file("dash.db")).unwrap();
    db.execute_batch("ALTER TABLE calls DROP COLUMN tokens_known; PRAGMA user_version = 1;")
        .unwrap();
    drop(db);
    let calls = dir.store().calls(&CallFilter::default()).unwrap();
    let known: Vec<bool> = calls.iter().map(|c| c.tokens_known).collect();
    assert_eq!(known, [true, false, true]);
    assert_eq!(calls[0].out_tokens, 100);
}
