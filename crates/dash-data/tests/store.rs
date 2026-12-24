mod common;
#[path = "common/folder.rs"]
mod folder;
use common::*;
use dash_data::store::*;
use dash_types::*;
use folder::Folder;

fn key(offset: u64) -> LogKey {
    LogKey {
        file: "log-1".into(),
        offset,
    }
}

#[test]
fn a_file_from_a_newer_version_is_refused_and_not_changed() {
    let dir = Folder::new();
    let path = dir.file("dash.db");
    drop(dir.store());
    let db = rusqlite::Connection::open(&path).unwrap();
    db.pragma_update(None, "user_version", 99).unwrap();
    drop(db);
    let before = std::fs::read(&path).unwrap();
    let error = Store::open(&path)
        .err()
        .expect("must be refused")
        .to_string();
    assert!(error.contains("newer") && error.contains("99"), "{error}");
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn files_that_are_not_ours_are_refused_with_advice() {
    let dir = Folder::new();
    let path = dir.file("dash.db");
    std::fs::write(
        &path,
        "this is a text file, not a database, and it is long enough to have a header. ".repeat(20),
    )
    .unwrap();
    let before = std::fs::read(&path).unwrap();
    let error = Store::open(&path).err().unwrap();
    assert!(format!("{error:#}").contains("move it away"), "{error:#}");
    assert_eq!(std::fs::read(&path).unwrap(), before);

    let other = dir.file("other.db");
    let db = rusqlite::Connection::open(&other).unwrap();
    db.execute_batch("CREATE TABLE calls(x); INSERT INTO calls VALUES(1)")
        .unwrap();
    assert!(Store::open(&other).is_err());
    let left: i64 = db
        .query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get(0))
        .unwrap();
    assert_eq!(left, 1, "nothing was added to somebody else's file");
}

#[test]
fn every_field_of_a_call_survives_a_restart() {
    let dir = Folder::new();
    let mut c = Call {
        status: CallStatus::Truncated,
        reason: Some("context full: ünïcode".into()),
        profile: Some("p".into()),
        run_id: Some(7),
        task: Some(42),
        ttft_exact: true,
        draft_tokens: Some(30),
        draft_accepted: Some(0),
        source: CallSource::Gateway,
        caught_up: true,
        tokens_known: false,
        ..call("m", T0 + 0.25, 50.0)
    };
    c.id = dir.store().add_call(&c, None).unwrap();
    // The bare one keeps every "not known" as not known.
    let mut bare = Call {
        ts: T0 + 1.0,
        model: "m".into(),
        ..Default::default()
    };
    bare.id = dir.store().add_call(&bare, None).unwrap();
    assert_eq!(
        dir.store().calls(&CallFilter::default()).unwrap(),
        [c.with_cached(), bare.with_cached()]
    );
}

#[test]
fn a_repeated_key_gives_the_first_id_and_changes_nothing() {
    let dir = Folder::new();
    let mut s = dir.store();
    let id = s.add_call(&call("m", T0, 50.0), Some(&key(10))).unwrap();
    let again = s
        .add_call(&call("other", T0 + 9.0, 1.0), Some(&key(10)))
        .unwrap();
    assert_eq!(id, again);
    let ids = s
        .commit_calls(
            &[
                (call("x", T0, 1.0), key(10)),
                (call("m", T0 + 1.0, 60.0), key(u64::MAX)),
            ],
            "place",
            "2",
        )
        .unwrap();
    assert_eq!(ids[0], id);
    let rows = s.calls(&CallFilter::default()).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].model, "m");
    // The same place in another file is another call.
    let other = LogKey {
        file: "log-2".into(),
        offset: 10,
    };
    assert_ne!(s.add_call(&call("m", T0, 50.0), Some(&other)).unwrap(), id);
}

#[test]
fn a_failure_in_the_middle_of_a_commit_leaves_neither_calls_nor_the_value() {
    let dir = Folder::new();
    let mut s = dir.store();
    s.commit_calls(&[(call("good", T0, 50.0), key(1))], "place", "1")
        .unwrap();
    // The database itself fails at the second of three rows.
    let other = rusqlite::Connection::open(dir.file("dash.db")).unwrap();
    other
        .execute_batch("CREATE TRIGGER boom BEFORE INSERT ON calls WHEN new.model = 'bad' BEGIN SELECT raise(ABORT, 'disk trouble'); END")
        .unwrap();
    let batch = [
        (call("a", T0 + 1.0, 50.0), key(2)),
        (call("bad", T0 + 2.0, 50.0), key(3)),
        (call("c", T0 + 3.0, 50.0), key(4)),
    ];
    let error = s.commit_calls(&batch, "place", "4").unwrap_err();
    assert!(
        format!("{error:#}").contains("disk trouble"),
        "failed for another reason: {error:#}"
    );
    assert_eq!(s.calls(&CallFilter::default()).unwrap().len(), 1);
    assert_eq!(s.get("place").unwrap().as_deref(), Some("1"));
    // And the same batch goes in whole once the trouble is over.
    other.execute_batch("DROP TRIGGER boom").unwrap();
    assert_eq!(s.commit_calls(&batch, "place", "4").unwrap().len(), 3);
    assert_eq!(s.calls(&CallFilter::default()).unwrap().len(), 4);
    assert_eq!(s.get("place").unwrap().as_deref(), Some("4"));
}

#[test]
fn rows_at_fault_are_left_out_and_a_broken_database_is_not_their_fault() {
    let dir = Folder::new();
    let mut s = dir.store();
    let batch = [
        (call("a", T0 + 1.0, 50.0), key(2)),
        (call("no time", f64::NAN, 50.0), key(3)),
        (call("c", T0 + 3.0, 50.0), key(4)),
    ];
    assert!(s.commit_calls(&batch, "place", "4").is_err());
    let (ids, refused) = s.commit_what_can_be(&batch, "place", "4").unwrap();
    assert!(ids[0].is_some() && ids[1].is_none() && ids[2].is_some());
    assert!(
        refused.len() == 1 && refused[0].contains("no time"),
        "{refused:?}"
    );
    assert_eq!(s.calls(&CallFilter::default()).unwrap().len(), 2);
    assert_eq!(s.get("place").unwrap().as_deref(), Some("4"));

    let other = rusqlite::Connection::open(dir.file("dash.db")).unwrap();
    other
        .execute_batch("ALTER TABLE calls RENAME TO away")
        .unwrap();
    let next = [(call("d", T0 + 4.0, 50.0), key(5))];
    assert!(s.commit_what_can_be(&next, "place", "5").is_err());
    assert_eq!(s.get("place").unwrap().as_deref(), Some("4"));
}

#[test]
fn a_clock_that_jumps_deletes_no_history() {
    const DAY: f64 = 86_400.0;
    let dir = Folder::new();
    let mut s = dir.store();
    let days = |s: &Store| -> Vec<i64> {
        let rows = s.calls(&CallFilter::default()).unwrap();
        rows.iter().map(|c| ((c.ts - T0) / DAY) as i64).collect()
    };
    for day in 0..100 {
        s.add_call(&call("m", T0 + f64::from(day) * DAY, 50.0), None)
            .unwrap();
    }
    s.note_newest().unwrap();
    // Ten years ahead, first with nothing new and then with a call at that time.
    let wrong = T0 + 3650.0 * DAY;
    s.delete_old(wrong, 90.0 * DAY).unwrap();
    assert_eq!(days(&s)[0], 9);
    s.add_call(&call("m", wrong, 50.0), None).unwrap();
    s.delete_old(wrong + 1.0, 90.0 * DAY).unwrap();
    assert_eq!(days(&s)[0], 10, "one day further, not ten years");
    // Set right again, and then a day at a time.
    let mut now = T0 + 99.5 * DAY;
    s.delete_old(now, 90.0 * DAY).unwrap();
    for _ in 0..20 {
        now += DAY;
        s.delete_old(now, 90.0 * DAY).unwrap();
    }
    assert_eq!(days(&s)[0], 30);
}

#[test]
fn values_are_kept_replaced_and_removed() {
    let dir = Folder::new();
    dir.store().set("lease", Some("{}")).unwrap();
    let mut s = dir.store();
    assert_eq!(s.get("lease").unwrap().as_deref(), Some("{}"));
    s.set("lease", None).unwrap();
    assert_eq!(s.get("lease").unwrap(), None);
}

#[test]
fn import_takes_good_lines_once() {
    let dir = Folder::new();
    let file = dir.file("calls.jsonl");
    let line = |ts: f64| {
        format!(
            r#"{{"time": "2026-12-01T10:00:00", "ts": {ts}, "model": "mag", "profile": null, "prompt_tokens": 12, "prompt_s": 0.1, "out_tokens": 50, "gen_s": 1.0, "total_s": 1.1, "gen_tps": 50.0, "surprise": [1, 2]}}"#
        )
    };
    let mut text = format!("{}\r\n{}\n", line(T0 - 100.0), line(T0 - 90.0)).into_bytes();
    text.extend(b"{\"time\": \"2026-12-0\n\nnot json\n[1,2]\n\xff\xfe broken\n{\"ts\": \"x\", \"model\": \"mag\"}\n{\"model\": \"no time\"}\n");
    std::fs::write(&file, &text).unwrap();
    let mut s = dir.store();
    assert_eq!(s.import_calls(&dir.file("missing.jsonl")).unwrap(), 0);
    assert_eq!(s.import_calls(&file).unwrap(), 2);
    assert_eq!(s.import_calls(&file).unwrap(), 0);
    let rows = s.calls(&CallFilter::default()).unwrap();
    assert_eq!(
        (rows[0].out_tokens, rows[0].source, rows[0].ttft_ms),
        (50, CallSource::Counter, None)
    );

    // Deleted for their age, they do not come back; what the old program added since does come in.
    s.delete_older_than(T0).unwrap();
    text.extend(line(T0 + 5.0).into_bytes());
    std::fs::write(&file, &text).unwrap();
    assert_eq!(s.import_calls(&file).unwrap(), 1);
    // A new, shorter file is read from its start, without repeating rows that are already here.
    std::fs::write(&file, format!("{}\n{}", line(T0 + 5.0), line(T0 + 6.0))).unwrap();
    assert_eq!(s.import_calls(&file).unwrap(), 1);
}

#[test]
fn calls_are_filtered_and_paged_by_time() {
    let dir = Folder::new();
    let mut s = dir.store();
    for i in 0..10 {
        let mut c = call(
            if i % 2 == 0 { "even" } else { "odd" },
            T0 + f64::from(i),
            50.0,
        );
        c.run_id = Some(1 + i64::from(i / 5));
        if i == 3 {
            c.status = CallStatus::Rejected;
            c.project = None;
        }
        s.add_call(&c, None).unwrap();
    }
    // Read from the log later than the others, but it happened before them.
    let late = s.add_call(&call("even", T0 - 5.0, 50.0), None).unwrap();
    let ts = |f: CallFilter| {
        s.calls(&f)
            .unwrap()
            .iter()
            .map(|c| (c.ts - T0) as i64)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        ts(CallFilter {
            n: 3,
            ..Default::default()
        }),
        [7, 8, 9]
    );
    assert_eq!(
        ts(CallFilter {
            status: Some(CallStatus::Rejected),
            ..Default::default()
        }),
        [3]
    );
    assert_eq!(
        ts(CallFilter {
            run: Some(2),
            model: Some("odd".into()),
            ..Default::default()
        }),
        [5, 7, 9]
    );
    assert_eq!(
        ts(CallFilter {
            project: Some("novel".into()),
            n: 100,
            ..Default::default()
        })
        .len(),
        10
    );
    // Paging back in threes meets every call once.
    let (mut seen, mut before) = (Vec::new(), None);
    loop {
        let page = s
            .calls(&CallFilter {
                n: 3,
                before,
                ..Default::default()
            })
            .unwrap();
        let Some(first) = page.first() else { break };
        before = Some(first.id);
        seen.splice(0..0, page.iter().map(|c| c.ts));
    }
    assert_eq!(seen.len(), 11);
    assert!(seen.is_sorted());
    assert_eq!(before, Some(late));
}

#[test]
fn the_gateway_adds_to_the_log_row() {
    let dir = Folder::new();
    let mut s = dir.store();
    let id = s.add_call(&call("m", T0, 50.0), Some(&key(1))).unwrap();
    s.enrich_call(id, "chatbot", 321.0).unwrap();
    let c = &s.calls(&CallFilter::default()).unwrap()[0];
    assert_eq!(
        (c.project.as_deref(), c.ttft_ms, c.ttft_exact),
        (Some("chatbot"), Some(321.0), true)
    );
    assert!(
        s.enrich_call(999, "x", 1.0)
            .unwrap_err()
            .to_string()
            .contains("999")
    );
}

#[test]
fn the_usual_speed_comes_from_good_calls_of_some_length() {
    let dir = Folder::new();
    let mut s = dir.store();
    assert_eq!(s.median_tps("m").unwrap(), None);
    for (i, tps) in [70.0, 80.0, 90.0].iter().enumerate() {
        s.add_call(&call("m", T0 + i as f64, *tps), None).unwrap();
    }
    s.add_call(
        &Call {
            out_tokens: 19,
            ..call("m", T0, 5000.0)
        },
        None,
    )
    .unwrap();
    s.add_call(
        &Call {
            status: CallStatus::Cancelled,
            ..call("m", T0, 1.0)
        },
        None,
    )
    .unwrap();
    s.add_call(&call("other", T0, 1.0), None).unwrap();
    assert_eq!(s.median_tps("m").unwrap(), Some(80.0));
    // Only the last 200 count.
    for i in 0..200 {
        s.add_call(&call("m", T0 + 100.0 + f64::from(i), 20.0), None)
            .unwrap();
    }
    assert_eq!(s.median_tps("m").unwrap(), Some(20.0));
}

#[test]
fn reuse_leaves_out_calls_that_cannot_show_it() {
    let dir = Folder::new();
    let mut s = dir.store();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64();
    s.add_call(&call("m", now - 60.0, 50.0), None).unwrap();
    s.add_call(
        &Call {
            project: Some("other".into()),
            ..call("m", now - 50.0, 50.0)
        },
        None,
    )
    .unwrap();
    s.add_call(
        &Call {
            source: CallSource::Counter,
            reused_tokens: 0,
            ..call("m", now - 40.0, 50.0)
        },
        None,
    )
    .unwrap();
    s.add_call(
        &Call {
            status: CallStatus::Rejected,
            prompt_tokens: 9000,
            ..call("m", now - 30.0, 50.0)
        },
        None,
    )
    .unwrap();
    s.add_call(&call("m", now - 8.0 * 86400.0, 50.0), None)
        .unwrap();
    let all = s.reuse(None, 7.0).unwrap();
    assert_eq!(
        (
            all.len(),
            all[0].calls,
            all[0].prompt_tokens,
            all[0].reused_tokens
        ),
        (1, 2, 2000, 1000)
    );
    assert_eq!(s.reuse(Some("novel"), 7.0).unwrap()[0].calls, 1);
    assert!(s.reuse(Some("nobody"), 7.0).unwrap().is_empty());
}
