mod common;
#[path = "common/folder.rs"]
mod folder;
use common::*;
use dash_data::store::*;
use dash_types::*;
use folder::Folder;

fn run(profile: &str, started: f64) -> Run {
    Run {
        project: "novel".into(),
        profile: profile.into(),
        name: "night".into(),
        engine: "default".into(),
        started,
        settings: [("ctx".into(), "16384".into())].into(),
        ..Default::default()
    }
}

fn event(ts: f64, severity: Severity, kind: &str) -> RunEvent {
    RunEvent {
        ts,
        severity,
        kind: kind.into(),
        text: format!("about {kind}"),
    }
}

#[test]
fn a_summary_counts_what_happened() {
    let dir = Folder::new();
    let mut s = dir.store();
    let id = s.start_run(&run("p", T0)).unwrap();
    for i in 0..10 {
        let c = Call {
            run_id: Some(id),
            ttft_ms: Some(100.0 * f64::from(i + 1)),
            ..call("mag", T0 + f64::from(i) * 5.0, 10.0 * f64::from(i + 1))
        };
        s.add_call(&c, None).unwrap();
    }
    s.add_call(
        &Call {
            run_id: Some(id),
            status: CallStatus::Rejected,
            prompt_tokens: 9000,
            reused_tokens: 0,
            out_tokens: 0,
            gen_tps: None,
            ttft_ms: None,
            ..call("gemma", T0 + 60.0, 1.0)
        },
        None,
    )
    .unwrap();
    // One token has no speed worth the name.
    s.add_call(
        &Call {
            run_id: Some(id),
            status: CallStatus::Cancelled,
            out_tokens: 1,
            gen_tps: Some(1e6),
            ttft_ms: None,
            ..call("gemma", T0 + 61.0, 50.0)
        },
        None,
    )
    .unwrap();
    s.add_call(&call("mag", T0 + 3.0, 1.0), None).unwrap(); // not in this run
    for (i, spill) in [(0.0, 10.0), (30.0, 400.0), (90.0, 20.0)] {
        let m = |name: &str| ModelSample {
            model: name.into(),
            spill_mib: Some(spill),
            ..Default::default()
        };
        s.add_sample(&Sample {
            ts: T0 + i,
            run_id: Some(id),
            vram_mib: Some(8000.0 + spill),
            models: vec![m("mag"), m("gemma")],
            ..Default::default()
        })
        .unwrap();
    }
    s.add_event(id, &event(T0 + 1.0, Severity::Info, "started"))
        .unwrap();
    s.add_event(id, &event(T0 + 20.0, Severity::Warning, "restart"))
        .unwrap();
    s.add_event(id, &event(T0 + 30.0, Severity::Problem, "spill"))
        .unwrap();
    s.end_run(id, RunStatus::Finished, T0 + 100.0).unwrap();
    s.end_run(id, RunStatus::Failed, T0 + 200.0).unwrap();

    let r = s.run(id).unwrap().unwrap();
    assert_eq!(
        (r.status, r.ended, r.settings["ctx"].as_str()),
        (RunStatus::Finished, Some(T0 + 100.0), "16384")
    );
    let y = r.summary;
    assert_eq!(
        (
            y.calls,
            y.ok,
            y.rejected,
            y.cancelled,
            y.errors,
            y.truncated
        ),
        (12, 10, 1, 1, 0, 0)
    );
    assert_eq!(
        (y.prompt_tokens, y.reused_tokens, y.out_tokens),
        (11000, 5500, 1001)
    );
    assert_eq!(
        (y.tps_p50, y.ttft_p50_ms, y.ttft_p95_ms),
        (Some(50.0), Some(500.0), Some(1000.0))
    );
    assert_eq!(
        (y.vram_peak_mib, y.spill_peak_mib),
        (Some(8400.0), Some(800.0))
    );
    assert_eq!(y.restarts, 1);
    assert_eq!(
        y.warnings
            .iter()
            .map(|w| w.kind.as_str())
            .collect::<Vec<_>>(),
        ["restart", "spill"]
    );
    assert_eq!((y.slowest.len(), y.slowest[0].gen_tps), (5, Some(10.0)));
    assert_eq!(
        y.by_model
            .iter()
            .map(|m| (m.model.as_str(), m.calls, m.not_ok, m.tps_p50))
            .collect::<Vec<_>>(),
        [("gemma", 2, 2, None), ("mag", 10, 0, Some(50.0))]
    );
}

#[test]
fn a_run_without_data_knows_nothing_rather_than_zero() {
    let dir = Folder::new();
    let mut s = dir.store();
    let id = s.start_run(&run("p", T0)).unwrap();
    let y = s.run(id).unwrap().unwrap().summary;
    assert_eq!(
        (
            y.calls,
            y.tps_p50,
            y.ttft_p95_ms,
            y.vram_peak_mib,
            y.spill_peak_mib
        ),
        (0, None, None, None, None)
    );
    assert!(s.run(id + 1).unwrap().is_none());
    assert!(s.end_run(id + 1, RunStatus::Finished, T0).is_err());
    assert!(
        s.add_event(id + 1, &event(T0, Severity::Info, "x"))
            .is_err()
    );
}

#[test]
fn open_runs_are_found_again_and_lists_are_newest_first() {
    let dir = Folder::new();
    let (a, b) = {
        let mut s = dir.store();
        let a = s.start_run(&run("a", T0)).unwrap();
        s.end_run(a, RunStatus::Failed, T0 + 5.0).unwrap();
        (a, s.start_run(&run("b", T0 + 10.0)).unwrap())
    };
    let mut s = dir.store();
    assert_eq!(
        s.open_runs()
            .unwrap()
            .iter()
            .map(|r| r.id)
            .collect::<Vec<_>>(),
        [b]
    );
    s.start_run(&Run {
        project: "other".into(),
        ..run("c", T0 + 20.0)
    })
    .unwrap();
    assert_eq!(
        s.runs(Some("novel"), 10)
            .unwrap()
            .iter()
            .map(|r| r.id)
            .collect::<Vec<_>>(),
        [b, a]
    );
    assert_eq!(s.runs(None, 1).unwrap()[0].profile, "c");
}

#[test]
fn old_rows_go_but_a_kept_run_keeps_its_own() {
    let dir = Folder::new();
    let mut s = dir.store();
    let old = s.start_run(&run("old", T0)).unwrap();
    s.add_event(old, &event(T0, Severity::Problem, "x"))
        .unwrap();
    s.end_run(old, RunStatus::Finished, T0 + 60.0).unwrap();
    let long = s.start_run(&run("long", T0)).unwrap();
    for id in [None, Some(old), Some(long)] {
        s.add_call(
            &Call {
                run_id: id,
                ..call("m", T0 + 5.0, 50.0)
            },
            None,
        )
        .unwrap();
        s.add_call(
            &Call {
                run_id: id,
                ..call("m", T0 + 5000.0, 50.0)
            },
            None,
        )
        .unwrap();
    }
    for i in 0..200 {
        let run_id = if i < 100 { old } else { long };
        s.add_sample(&Sample {
            ts: T0 + f64::from(i),
            run_id: Some(run_id),
            vram_mib: Some(f64::from(i)),
            ..Default::default()
        })
        .unwrap();
    }
    s.delete_older_than(T0 + 3600.0).unwrap();
    assert!(s.run(old).unwrap().is_none());
    let kept = s.run(long).unwrap().unwrap().summary;
    assert_eq!((kept.calls, kept.vram_peak_mib), (2, Some(199.0)));
    assert_eq!(s.calls(&CallFilter::default()).unwrap().len(), 4);
    // Ids are not used twice, so an old link cannot open the wrong run.
    assert!(s.start_run(&run("new", T0)).unwrap() > long);
}

/// A run of `n` calls at about `tps`.
fn finished(s: &mut Store, r: Run, n: u32, model: &str, tps: f64, prompt: u64) -> i64 {
    let started = r.started;
    let id = s.start_run(&r).unwrap();
    for i in 0..n {
        let c = Call {
            run_id: Some(id),
            prompt_tokens: prompt,
            ..call(model, started + 10.0 * f64::from(i), tps + f64::from(i % 3))
        };
        s.add_call(&c, None).unwrap();
    }
    s.end_run(id, RunStatus::Finished, started + 1000.0)
        .unwrap();
    id
}

fn better(c: &Compare, label: &str) -> Option<String> {
    c.rows
        .iter()
        .find(|r| r.label.starts_with(label))
        .unwrap_or_else(|| panic!("no row {label}"))
        .better
        .clone()
}

#[test]
fn compare_names_the_better_run_only_for_a_real_difference() {
    let dir = Folder::new();
    let mut s = dir.store();
    let a = finished(&mut s, run("p", T0), 20, "m", 50.0, 1000);
    let near = finished(&mut s, run("p", T0), 20, "m", 52.0, 1000);
    let fast = finished(&mut s, run("p", T0), 20, "m", 80.0, 1000);
    let c = s.compare(a, near).unwrap();
    assert!(
        c.notes.is_empty(),
        "same work, same settings: {:?}",
        c.notes
    );
    assert_eq!(better(&c, "Output speed"), None);
    let c = s.compare(a, fast).unwrap();
    assert_eq!(better(&c, "Output speed").as_deref(), Some("b"));
    assert_eq!(
        better(&s.compare(fast, a).unwrap(), "Output speed").as_deref(),
        Some("a")
    );
    let row = c
        .rows
        .iter()
        .find(|r| r.label.starts_with("Output speed"))
        .unwrap();
    assert!((row.change_pct.unwrap() - 58.8).abs() < 0.1, "{row:?}");
    // Not measured is a gap, not 0, and gives no verdict.
    let vram = c
        .rows
        .iter()
        .find(|r| r.label.starts_with("Card memory"))
        .unwrap();
    assert_eq!(
        (vram.a, vram.change_pct, vram.better.clone()),
        (None, None, None)
    );
    assert!(s.compare(a, 999).unwrap_err().to_string().contains("999"));
}

#[test]
fn compare_says_when_runs_are_not_comparable() {
    let dir = Folder::new();
    let mut s = dir.store();
    let a = finished(&mut s, run("p", T0), 20, "m", 50.0, 1000);
    let few = finished(&mut s, run("p", T0), 4, "m", 90.0, 1000);
    let model = finished(&mut s, run("p", T0), 20, "gemma", 50.0, 1000);
    let long = finished(&mut s, run("p", T0), 20, "m", 50.0, 9000);
    let mut r = run("p", T0);
    r.settings.insert("ctx".into(), "12288".into());
    let changed = finished(&mut s, r, 20, "m", 50.0, 1000);
    let notes = |b| s.compare(a, b).unwrap().notes.join("\n");
    assert!(notes(few).contains("only 4 calls"), "{}", notes(few));
    assert_eq!(better(&s.compare(a, few).unwrap(), "Output speed"), None);
    assert!(notes(model).contains("different models") && notes(model).contains("gemma"));
    assert!(
        notes(long).contains("very different in size"),
        "{}",
        notes(long)
    );
    assert!(
        notes(changed).contains("ctx 16384 → 12288"),
        "{}",
        notes(changed)
    );
}

/// The run that goes on keeps its sums, and another program that opens the file has to work them out from all calls.
#[test]
fn sums_kept_up_to_date_are_those_of_all_calls() {
    use CallStatus::*;
    let f = Folder::new();
    let mut s = f.store();
    let mut run = |name: &str| {
        let run = Run {
            name: name.into(),
            started: T0,
            ..Run::default()
        };
        s.start_run(&run).unwrap()
    };
    let (one, two) = (run("one"), run("two"));
    let mut ids = vec![];
    for i in 0..200u32 {
        // Not in the order of time, as when the log is caught up.
        let ts = T0 + f64::from(i * 37 % 200);
        let mut c = call(
            ["a", "b", "c"][i as usize % 3],
            ts,
            20.0 + f64::from(i % 41),
        );
        c.run_id = Some(if i % 5 == 0 { two } else { one });
        c.status = [Ok, Ok, Ok, Rejected, Error, Cancelled, Truncated][i as usize % 7];
        c.tokens_known = i % 11 != 0;
        c.total_s = f64::from(i % 13);
        c.ttft_ms = (i % 6 != 0).then_some(f64::from(i % 17));
        c.draft_tokens = (i % 2 == 0).then_some(7);
        ids.push(s.add_call(&c, None).unwrap());
        if i % 3 == 0 {
            let earlier = ids[i as usize * 7 % ids.len()];
            s.enrich_call(earlier, "other", f64::from(i % 19)).unwrap();
        }
        if i % 4 == 0 {
            let other = f.store();
            for run in [one, one, two] {
                assert_eq!(s.run(run).unwrap(), other.run(run).unwrap(), "call {i}");
            }
        }
    }
    let before = s.run(one).unwrap().unwrap().summary;
    assert_eq!(before.calls, 160);
    s.end_run(one, RunStatus::Finished, T0 + 300.0).unwrap();
    assert_eq!(s.run(one).unwrap().unwrap().summary, before);
}
