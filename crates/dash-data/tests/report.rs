mod common;
#[path = "common/folder.rs"]
mod folder;
use common::*;
use dash_data::report::html;
use dash_data::store::*;
use dash_types::*;
use folder::Folder;

const NASTY: &str = "<script>alert(1)</script>\"'&\u{202E}";

/// A night through the real store: two models, a gap, a restart.
fn night(name: &str) -> (Run, History) {
    let dir = Folder::new();
    let mut s = dir.store();
    let run = Run {
        project: name.into(),
        profile: name.into(),
        name: name.into(),
        engine: "b9524".into(),
        started: T0,
        settings: [
            ("ctx".to_string(), "16384".to_string()),
            (name.to_string(), name.to_string()),
        ]
        .into(),
        ..Default::default()
    };
    let id = s.start_run(&run).unwrap();
    for i in (0..5400u32)
        .step_by(5)
        .filter(|i| !(2000..2600).contains(i))
    {
        let wave = (f64::from(i) / 300.0).sin() * 6.0;
        let m = |model: &str, tps: f64| ModelSample {
            model: model.into(),
            tps: Some(tps + wave),
            spill_mib: Some(20.0),
            ..Default::default()
        };
        s.add_sample(&Sample {
            ts: T0 + f64::from(i),
            run_id: Some(id),
            vram_mib: Some(8900.0),
            models: vec![m(name, 72.0), m("gemma-4-E2B-it-Q4_K_M", 110.0)],
            ..Default::default()
        })
        .unwrap();
    }
    for i in 0..60 {
        let model = if i % 3 == 0 {
            "gemma-4-E2B-it-Q4_K_M"
        } else {
            name
        };
        let mut c = Call {
            run_id: Some(id),
            out_tokens: 2000,
            total_s: 26.0 + f64::from(i % 7),
            draft_tokens: Some(100),
            draft_accepted: Some(60),
            ..call(model, T0 + 90.0 * f64::from(i), 75.0)
        };
        c.reason = Some(name.into());
        if i == 40 {
            c.status = CallStatus::Truncated;
        }
        s.add_call(&c, None).unwrap();
    }
    s.add_event(
        id,
        &RunEvent {
            ts: T0 + 2000.0,
            severity: Severity::Problem,
            kind: "restart".into(),
            text: format!("The server crashed and was started again. {name}"),
        },
    )
    .unwrap();
    s.end_run(id, RunStatus::Finished, T0 + 5400.0).unwrap();
    let h = s
        .history(&HistoryQuery {
            metric: "tps".into(),
            from: T0,
            to: T0 + 5400.0,
            run: Some(id),
            points: 300,
            ..Default::default()
        })
        .unwrap();
    (s.run(id).unwrap().unwrap(), h)
}

#[test]
fn outside_text_is_only_ever_text() {
    let (run, speed) = night(NASTY);
    let page = html(&run, &speed);
    assert!(!page.contains("<script") && !page.contains('\u{202E}'));
    assert!(
        page.matches("&lt;script&gt;alert(1)&lt;/script&gt;&quot;&#39;&amp;")
            .count()
            >= 8
    );
    // Nothing is fetched, and nothing can run.
    for forbidden in ["http://", "https://", "src=", "href=", "url(", "@import"] {
        assert!(!page.contains(forbidden), "{forbidden}");
    }
    assert!(page.contains("default-src 'none'"));
}

#[test]
fn the_page_tells_the_night() {
    let (run, speed) = night("MN-12B-Mag-Mell-R1-Q4_K_M");
    let page = html(&run, &speed);
    for part in [
        "Finished",
        "1 h 30 min",
        "started again",
        "1 cut short",
        "8,900 MiB",
        "60% of",
        "prefers-color-scheme:dark",
        "@media print",
        "2026-12-24 01:30",
    ] {
        assert!(page.contains(part), "no {part}");
    }
    // One line for each model, broken where nothing was measured.
    let lines: Vec<&str> = page
        .split("<path class=\"s")
        .skip(1)
        .map(|p| p.split("\"/>").next().unwrap())
        .collect();
    assert_eq!(lines.len(), 2);
    for line in lines {
        assert_eq!(line.matches('M').count(), 2, "one gap makes two pieces");
    }
    // Kept for looking at in a browser.
    std::fs::write(
        std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("report.html"),
        &page,
    )
    .unwrap();
}

#[test]
fn an_empty_run_still_makes_a_page() {
    let page = html(
        &Run {
            id: 3,
            started: T0,
            ..Default::default()
        },
        &History::default(),
    );
    assert!(
        page.contains("No speeds were recorded")
            && page.contains("No warnings")
            && page.ends_with("</html>")
    );
    assert!(!page.contains("NaN") && !page.contains("inf"));
}
