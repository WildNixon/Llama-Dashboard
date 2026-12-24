use dash_data::bench::*;
use dash_types::*;

fn change(setting: &str, value: &str) -> BenchChange {
    BenchChange {
        setting: setting.into(),
        value: value.into(),
    }
}
fn model() -> ProfileModel {
    ProfileModel {
        id: "mag".into(),
        ctx: Some(16384),
        slots: Some(1),
        ..Default::default()
    }
}
fn base(tps: &[f64]) -> BenchResult {
    BenchResult {
        spill_mib: Some(50.0),
        ..summarise(None, tps, &[100.0])
    }
}
fn result(setting: &str, value: &str, tps: &[f64]) -> BenchResult {
    BenchResult {
        spill_mib: Some(50.0),
        same_output: Some(true),
        ..summarise(Some(change(setting, value)), tps, &[100.0])
    }
}

#[test]
fn default_tests_say_why_one_cannot_be_measured() {
    let all = [
        change("ctx", "12288"),
        change("cache-type", "q8_0"),
        change("spec-type", "ngram-mod"),
        change("slots", "2"),
    ];
    let named = |m: &ProfileModel| -> Vec<BenchChange> {
        default_tests(m).into_iter().map(|t| t.0).collect()
    };
    let measured = |m: &ProfileModel| -> Vec<BenchChange> {
        let can = default_tests(m).into_iter().filter(|t| t.1.is_none());
        can.map(|t| t.0).collect()
    };
    assert_eq!(
        (named(&model()), measured(&model())),
        (all.to_vec(), all.to_vec())
    );
    // Every one of them really changes the model, and one thing at a time.
    for t in &all {
        assert_ne!(apply(&model(), t).unwrap(), model());
    }
    let mut done = model();
    for t in &all[1..] {
        done = apply(&done, t).unwrap();
    }
    for ctx in [None, Some(1024)] {
        done.ctx = ctx;
        assert_eq!((named(&done).len(), measured(&done).len()), (4, 0));
    }
    let mut half = model();
    half.flags.insert("ctk".into(), "q8_0".into());
    assert!(
        measured(&half).contains(&all[1]),
        "only one of the two is compressed"
    );
}

#[test]
fn apply_sets_one_thing_and_refuses_nonsense() {
    let m = apply(&model(), &change("cache-type", "q8_0")).unwrap();
    assert_eq!(m.flags.len(), 2);
    assert_eq!(
        (
            m.flags["cache-type-k"].as_str(),
            m.flags["cache-type-v"].as_str()
        ),
        ("q8_0", "q8_0")
    );
    let mut short = model();
    short.flags.insert("ctk".into(), "f16".into());
    let m = apply(&short, &change("cache-type-k", "q4_0")).unwrap();
    assert_eq!(
        m.flags.into_iter().collect::<Vec<_>>(),
        [("cache-type-k".to_string(), "q4_0".to_string())]
    );
    assert_eq!(
        apply(&model(), &change("ctx", "8192")).unwrap().ctx,
        Some(8192)
    );
    assert_eq!(
        apply(&model(), &change("--batch-size", "512"))
            .unwrap()
            .flags["batch-size"],
        "512"
    );
    for (s, v) in [
        ("ctx", "lots"),
        ("ctx", "0"),
        ("slots", "0"),
        ("slots", "-1"),
        ("cache-type", "q9"),
        ("port", "1"),
        ("np", "2"),
        ("", "x"),
        ("a b", "x"),
        ("threads", ""),
        ("threads", "4\nmodel = x"),
    ] {
        let e = apply(&model(), &change(s, v)).expect_err(s).to_string();
        assert!(e.len() > 20, "{s}: {e}");
    }
}

#[test]
fn a_speed_test_changes_speed_and_memory_only() {
    let to = |flag: &str, value: &str| apply(&model(), &change(flag, value));
    for flag in [
        "log-file",
        "slot-save-path",
        "kv-offload-dir",
        "cache-disk",
        "cdisk",
        "lcd",
        "lookup-cache-dynamic",
    ] {
        assert!(
            to(flag, "C:/Users/me/book.txt").is_err(),
            "{flag} writes a file"
        );
    }
    for flag in [
        "model",
        "m",
        "md",
        "hf-repo",
        "host",
        "port",
        "api-key",
        "tools",
        "rpc",
        "no-such-flag",
    ] {
        assert!(to(flag, "x").is_err(), "{flag}");
    }
    for (flag, value) in [
        ("--ubatch-size", "1024"),
        ("flash-attn", "on"),
        ("n-cpu-moe", "8"),
        ("cache-reuse", "256"),
        ("spec-type", "ngram-mod"),
        ("spec-draft-n-max", "5"),
        ("ngl", "40"),
        ("no-mmap", "true"),
        ("tb", "8"),
    ] {
        let m = to(flag, value).unwrap();
        assert_eq!(m.flags[flag.trim_start_matches('-')], value);
    }
}

#[test]
fn a_summary_is_median_low_and_high() {
    let r = summarise(None, &[70.0, 90.0, 80.0], &[]);
    assert_eq!(
        (r.samples, r.tps, r.tps_low, r.tps_high, r.ttft_ms),
        (3, Some(80.0), Some(70.0), Some(90.0), None)
    );
    let none = summarise(None, &[], &[]);
    assert_eq!((none.samples, none.tps, none.tps_low), (0, None, None));
}

#[test]
fn a_tie_keeps_the_current_settings() {
    let tie = [
        base(&[78.0, 79.0, 80.0]),
        result("ctx", "12288", &[80.5, 81.0, 82.0]), // clear of the baseline, but under 5%
        result("cache-type", "q8_0", &[79.0, 90.0, 95.0]), // faster, but its lowest is not above the baseline's highest
        result("slots", "2", &[40.0, 41.0, 42.0]),
    ];
    let (advice, pick) = decide(&tie);
    assert_eq!(pick, None);
    assert!(
        advice.starts_with("Keep the current settings.")
            && advice.contains("79")
            && advice.contains("+14%"),
        "{advice}"
    );
}

#[test]
fn a_clear_gain_is_recommended_with_its_numbers() {
    let mut r = [
        base(&[78.0, 79.0, 80.0]),
        result("ctx", "12288", &[85.0, 86.0, 87.0]),
        result("spec-type", "ngram-mod", &[99.0, 100.0, 101.0]),
    ];
    let (advice, pick) = decide(&r);
    assert_eq!(pick, Some(change("spec-type", "ngram-mod")));
    assert!(
        advice.contains("100") && advice.contains("79") && advice.contains("+27%"),
        "{advice}"
    );
    assert!(
        !advice.contains("read the text first") && advice.contains("12,288: 86"),
        "{advice}"
    );
    // Different text, or text nobody compared, has to be read.
    for same in [Some(false), None] {
        r[2].same_output = same;
        let (advice, pick) = decide(&r);
        assert!(
            pick.is_some() && advice.contains("read the text first"),
            "{advice}"
        );
    }
    // When about as fast, the one that leaves the text alone is preferred.
    r[1] = result("ctx", "12288", &[97.0, 98.0, 99.0]);
    assert_eq!(decide(&r).1, Some(change("ctx", "12288")));
}

#[test]
fn removing_a_spill_counts_without_a_gain_in_speed() {
    let mut r = [
        base(&[78.0, 79.0, 80.0]),
        result("ctx", "12288", &[78.0, 79.0, 80.0]),
    ];
    r[0].spill_mib = Some(1800.0);
    let (advice, pick) = decide(&r);
    assert_eq!(pick, Some(change("ctx", "12288")));
    assert!(
        advice.contains("1,800") && advice.contains("longest call"),
        "{advice}"
    );
    r[1].spill_mib = None;
    assert_eq!(decide(&r).1, None, "not measured is not removed");
    r[1] = result("ctx", "12288", &[60.0, 61.0, 62.0]);
    assert_eq!(decide(&r).1, None, "but not at the price of speed");
}

#[test]
fn failures_are_told_and_never_recommended() {
    let broken = BenchResult {
        error: Some("the model did not load".into()),
        ..result("cache-type", "q8_0", &[200.0, 201.0])
    };
    let (advice, pick) = decide(&[base(&[78.0]), broken.clone()]);
    assert!(
        pick.is_none() && advice.contains("did not load"),
        "{advice}"
    );
    let (advice, pick) = decide(&[
        BenchResult {
            change: None,
            ..broken
        },
        result("ctx", "12288", &[80.0]),
    ]);
    assert!(
        pick.is_none() && advice.contains("nothing to compare"),
        "{advice}"
    );
    assert!(decide(&[]).0.starts_with("Keep"));
}

#[test]
fn more_slots_are_judged_by_what_they_get_done_together() {
    let two = BenchResult {
        total_tps: Some(110.0),
        ..result("slots", "2", &[54.0, 55.0, 56.0])
    };
    let (advice, pick) = decide(&[base(&[78.0, 79.0, 80.0]), two]);
    assert!(
        pick.is_none() && advice.contains("110") && advice.contains("several calls at once"),
        "{advice}"
    );
}

#[test]
fn the_prompts_are_fixed_and_one_is_long() {
    let p = prompts();
    assert_eq!(p, prompts());
    assert!(
        p[0].len() < 200 && p[1].len() > 1500 && p[1].len() < 3000,
        "{}",
        p[1].len()
    );
}
