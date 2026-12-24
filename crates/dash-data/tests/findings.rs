//! Every rule: once where it must speak, and once on data where it must not.
mod common;
use common::*;
use dash_data::findings::*;
use dash_types::*;

const M: &str = "mag";

/// A healthy server: one model, room on the card, answered a second ago.
fn healthy() -> State {
    let slot = Slot {
        busy: true,
        n_ctx: 16384,
        ctx_used: 9000,
        ..Default::default()
    };
    let model = Model {
        id: M.into(),
        status: "loaded".into(),
        ctx: Some(16384),
        activity: Some(Activity::Generating),
        vram_dedicated_mib: Some(7900.0),
        vram_shared_mib: Some(120.0),
        stats: Some(Stats {
            slots: vec![slot],
            slots_ok: true,
            read_at: T0 - 1.0,
            ..Default::default()
        }),
        speed: speed_limit(Some(912.0), "mag.gguf", Some(7_500_000_000), 78.0),
        ..Default::default()
    };
    State {
        ok: true,
        ready: true,
        time: T0,
        server: Server {
            phase: Phase::Running,
            responsive: Some(true),
            uptime: Some(600),
            port: 8080,
            ..Default::default()
        },
        models: vec![model],
        gpu: Some(vec![Gpu {
            used_mib: Some(8900.0),
            total_mib: Some(10240.0),
            ..Default::default()
        }]),
        watched: vec![Watched {
            port: 8090,
            name: "phi".into(),
            ..Default::default()
        }],
        ..Default::default()
    }
}

/// `n` calls, one after the other.
fn row(n: u32, tps: f64) -> Vec<Call> {
    (0..n)
        .map(|i| call(M, T0 - 800.0 + 40.0 * f64::from(i), tps))
        .collect()
}

fn look(state: &State, calls: &[Call], usual: Option<f64>) -> Vec<Finding> {
    let medians: Vec<(String, f64)> = usual.map(|u| (M.to_string(), u)).into_iter().collect();
    let cache = [(M.to_string(), 8192)];
    let all = findings(&Facts {
        state: Some(state),
        calls,
        medians: &medians,
        system_memory_mib: Some(32600.0),
        cache_ram_mib: &cache,
    });
    for f in &all {
        assert!(
            f.evidence.chars().any(|c| c.is_ascii_digit()),
            "no numbers: {f:?}"
        );
        assert!(!f.title.is_empty() && f.suggestion.len() > 20, "{f:?}");
    }
    all
}

fn keys(f: &[Finding]) -> Vec<&str> {
    f.iter().map(|f| f.id.as_str()).collect()
}

fn only<'a>(f: &'a [Finding], key: &str) -> &'a Finding {
    assert_eq!(keys(f), [key], "{f:#?}");
    &f[0]
}

#[test]
fn nothing_is_wrong_with_healthy_or_missing_data() {
    assert!(findings(&Facts::default()).is_empty());
    assert!(look(&State::default(), &[], None).is_empty());
    let f = look(&healthy(), &row(12, 78.0), Some(80.0));
    assert!(f.is_empty(), "{f:#?}");
    assert!(
        look(&healthy(), &row(12, 78.0), None).is_empty(),
        "a new model has no usual speed yet"
    );
}

#[test]
fn spill() {
    let mut s = healthy();
    s.models[0].vram_shared_mib = Some(1500.0);
    s.lease.holder = Some(Lease {
        project: "novel".into(),
        ..Default::default()
    });
    let f = look(&s, &[], None);
    let f = only(&f, "spill");
    assert!(
        f.evidence.contains("1,500") && f.suggestion.contains("12,288"),
        "{f:?}"
    );
    assert_eq!(
        (f.model.as_deref(), f.project.as_deref()),
        (Some(M), Some("novel"))
    );
    // Not known is not a spill, and neither is the little that every program has.
    for quiet in [None, Some(290.0)] {
        s.models[0].vram_shared_mib = quiet;
        assert!(look(&s, &[], None).is_empty());
    }
}

#[test]
fn slow_output() {
    let calls: Vec<Call> = (0..4)
        .map(|i| call(M, T0 - 800.0 + 100.0 * f64::from(i), 20.0))
        .collect();
    let mut s = healthy();
    s.models[0].speed = None;
    let f = look(&s, &calls, Some(78.0));
    let f = only(&f, "slow_output");
    assert!(
        f.evidence.contains("20 tokens") && f.evidence.contains("78"),
        "{f:?}"
    );
    assert_eq!(f.project.as_deref(), Some("novel"));

    // One slow call after loading; many short answers; two at the same time.
    let mut cold = row(4, 78.0);
    cold[0] = call(M, cold[0].ts, 10.0);
    assert!(look(&s, &cold, Some(78.0)).is_empty());
    let short: Vec<Call> = calls
        .iter()
        .map(|c| Call {
            out_tokens: 5,
            ..c.clone()
        })
        .collect();
    assert!(look(&s, &short, Some(78.0)).is_empty());
    let twice: Vec<Call> = calls
        .iter()
        .flat_map(|c| {
            [
                c.clone(),
                Call {
                    ts: c.ts + 0.5,
                    ..c.clone()
                },
            ]
        })
        .collect();
    assert!(
        look(&s, &twice, Some(78.0)).is_empty(),
        "sharing the card is not a fault"
    );
}

#[test]
fn speed_limit_drop() {
    let f = look(
        &healthy(),
        &[
            row(3, 78.0),
            vec![call(M, T0 - 60.0, 15.0), call(M, T0 - 30.0, 16.0)],
        ]
        .concat(),
        Some(78.0),
    );
    let f = only(&f, "speed_limit_drop");
    assert!(
        f.evidence.contains("13%") && f.evidence.contains("64%") && f.evidence.contains("122"),
        "{f:?}"
    );
    let once = [row(3, 78.0), vec![call(M, T0 - 30.0, 16.0)]].concat();
    assert!(look(&healthy(), &once, Some(78.0)).is_empty());
    assert!(look(&healthy(), &row(1, 15.0), Some(78.0)).is_empty());
}

#[test]
fn a_slowdown_shows_while_most_calls_are_still_fast() {
    let mut s = healthy();
    s.models[0].speed = None;
    let mut calls = row(20, 78.0);
    for (i, c) in calls.iter_mut().enumerate() {
        c.prompt_tokens = 1200;
        c.prompt_s = if i < 14 { 0.6 } else { 3.6 };
        if i >= 14 {
            *c = Call {
                gen_tps: Some(13.0),
                gen_s: 100.0 / 13.0,
                ..c.clone()
            };
        }
    }
    let keys = |usual| -> Vec<String> {
        look(&s, &calls, Some(usual))
            .into_iter()
            .map(|f| f.id)
            .collect()
    };
    assert_eq!(keys(78.0), ["slow_output", "slow_prompt"]);
    assert_eq!(keys(13.0), ["slow_output", "slow_prompt"], "a new model");
    // Over as soon as the latest calls are fast again.
    calls.extend(row(5, 78.0).into_iter().map(|c| Call {
        ts: c.ts + 805.0,
        prompt_s: 0.6,
        ..c
    }));
    assert!(look(&s, &calls, Some(78.0)).is_empty());
}

#[test]
fn both_kinds_of_slowness_at_ordinary_sizes() {
    let mut s = healthy();
    s.models[0].speed = None;
    // (usual calls, their speed, speed of the 6 after them), for reading 1,200 tokens and for writing them
    for (usual, fast, slow) in [(14, 600.0, 100.0), (30, 200.0, 30.0)] {
        for reading in [true, false] {
            let speeds = (0..usual + 6).map(|i| if i < usual { fast } else { slow });
            let mut ts = T0 - 890.0;
            let mut calls = vec![];
            for v in speeds {
                let s = 1200.0 / v;
                let (prompt_s, gen_s) = if reading { (s, 0.5) } else { (0.1, s) };
                ts += prompt_s + gen_s;
                calls.push(Call {
                    prompt_tokens: if reading { 1200 } else { 50 },
                    reused_tokens: 900,
                    out_tokens: if reading { 40 } else { 1200 },
                    gen_tps: Some(if reading { 80.0 } else { v }),
                    prompt_s,
                    gen_s,
                    total_s: prompt_s + gen_s,
                    ..call(M, ts, 80.0)
                });
            }
            let usual = if reading { 80.0 } else { fast };
            let found = look(&s, &calls, Some(usual));
            let want = if reading {
                "slow_prompt"
            } else {
                "slow_output"
            };
            assert_eq!(keys(&found), [want], "{fast} to {slow}");
        }
    }
}

#[test]
fn slow_prompt() {
    let slow: Vec<Call> = row(3, 78.0)
        .into_iter()
        .map(|c| Call {
            prompt_tokens: 6000,
            prompt_s: 60.0,
            reused_tokens: 9000,
            ..c
        })
        .collect();
    let f = look(&healthy(), &slow, None);
    assert!(keys(&f).contains(&"slow_prompt"), "{f:#?}");
    assert!(
        f.iter()
            .any(|f| f.evidence.contains("100 tokens per second") && f.evidence.contains("60 s")),
        "{f:#?}"
    );
    // A handful of tokens after reuse is slow per token and still instant.
    let tiny: Vec<Call> = slow
        .iter()
        .map(|c| Call {
            prompt_tokens: 3,
            prompt_s: 0.2,
            ..c.clone()
        })
        .collect();
    assert!(look(&healthy(), &tiny, None).is_empty());
}

#[test]
fn near_context() {
    let mut s = healthy();
    s.models[0].stats.as_mut().unwrap().slots[0].ctx_used = 15500;
    let f = look(&s, &[], None);
    let f = only(&f, "near_context");
    assert!(
        f.evidence.contains("15,500 of 16,384 tokens (95%)") && f.suggestion.contains("24,576"),
        "{f:?}"
    );
    // An idle slot only holds what the last call left behind.
    s.models[0].stats.as_mut().unwrap().slots[0].busy = false;
    assert!(look(&s, &[], None).is_empty());
    let big = Call {
        prompt_tokens: 15000,
        ..call(M, T0 - 9.0, 78.0)
    };
    only(&look(&s, &[big], None), "near_context");
}

#[test]
fn rejected_calls() {
    let mut calls = row(4, 78.0);
    calls[3] = Call {
        status: CallStatus::Rejected,
        reason: Some("the request exceeds the available context size".into()),
        out_tokens: 0,
        ..calls[3].clone()
    };
    let f = look(&healthy(), &calls, None);
    let f = only(&f, "rejected_calls");
    assert!(
        f.evidence.starts_with("1 of the last 4 calls")
            && f.evidence.contains("available context size"),
        "{f:?}"
    );
    assert!(f.suggestion.contains("16,384") && f.severity == Severity::Problem);
    // A failure in the middle is reported too, without advice about the context.
    calls[3] = Call {
        status: CallStatus::Error,
        reason: Some("compute error".into()),
        ..calls[3].clone()
    };
    let f = look(&healthy(), &calls, None);
    assert!(only(&f, "rejected_calls").title.contains("failed") && f[0].suggestion.contains("log"));
    // Someone going away is not a fault.
    calls[3].status = CallStatus::Cancelled;
    assert!(look(&healthy(), &calls, None).is_empty());
}

#[test]
fn truncated() {
    let mut calls = row(4, 78.0);
    calls[1].status = CallStatus::Truncated;
    let f = look(&healthy(), &calls, None);
    assert!(
        only(&f, "truncated")
            .evidence
            .contains("1 of the last 4 calls")
    );
}

#[test]
fn low_reuse() {
    let calls: Vec<Call> = row(12, 78.0)
        .into_iter()
        .map(|c| Call {
            prompt_tokens: 6000,
            prompt_s: 6.0,
            reused_tokens: 10,
            total_s: 8.0,
            ..c
        })
        .collect();
    let f = look(&healthy(), &calls, None);
    let f = only(&f, "low_reuse");
    assert!(
        f.severity == Severity::Info && f.evidence.contains("120 of 72,120"),
        "{f:?}"
    );
    // As true when a fast card makes little of it.
    let quick: Vec<Call> = calls
        .iter()
        .map(|c| Call {
            prompt_s: 0.1,
            ..c.clone()
        })
        .collect();
    only(&look(&healthy(), &quick, None), "low_reuse");
    let quiet = |change: fn(Call) -> Call| {
        let calls: Vec<Call> = calls.iter().cloned().map(change).collect();
        let f = look(&healthy(), &calls, None);
        assert!(f.is_empty(), "{f:#?}");
    };
    quiet(|c| Call {
        source: CallSource::Counter,
        ..c
    }); // cannot know
    quiet(|c| Call {
        prompt_tokens: 300,
        ..c
    }); // short
    quiet(|c| Call {
        reused_tokens: 5000,
        ..c
    });
    assert!(
        look(&healthy(), &calls[..5], None).is_empty(),
        "too few to say"
    );
}

#[test]
fn not_answering() {
    let mut s = healthy();
    s.models[0].activity = Some(Activity::NotAnswering);
    s.server.responsive = Some(false);
    // Older builds are silent while they read a piece of prompt.
    s.models[0].stats.as_mut().unwrap().read_at = T0 - 4.0;
    s.server.uptime = Some(5);
    assert!(look(&s, &[], None).is_empty());
    s.models[0].stats.as_mut().unwrap().read_at = T0 - 45.0;
    s.server.uptime = Some(600);
    let f = look(&s, &[], None);
    assert!(only(&f, "not_answering").evidence.contains("45 s"));
    s.models.clear();
    s.gpu = None;
    assert_eq!(only(&look(&s, &[], None), "not_answering").model, None);
}

#[test]
fn low_vram() {
    let mut s = healthy();
    s.gpu.as_mut().unwrap()[0].used_mib = Some(10140.0);
    let f = look(&s, &[], None);
    assert!(only(&f, "low_vram").evidence.contains("100 MiB are free"));
    s.gpu.as_mut().unwrap()[0].used_mib = None;
    assert!(look(&s, &[], None).is_empty());
}

#[test]
fn watched_sharing() {
    let mut s = healthy();
    s.watched[0].up = true;
    assert!(
        look(&s, &[], None).is_empty(),
        "some other program on that port"
    );
    s.watched[0].llama = true;
    let f = look(&s, &[], None);
    assert!(
        only(&f, "watched_sharing")
            .evidence
            .contains("phi on port 8090")
    );
    s.models.clear();
    assert!(
        look(&s, &[], None).is_empty(),
        "nothing of ours to share with"
    );
}

#[test]
fn cache_ram() {
    let fires = |cache: &[(String, i64)], memory| {
        let f = findings(&Facts {
            cache_ram_mib: cache,
            system_memory_mib: memory,
            ..Default::default()
        });
        f.iter().map(|f| f.evidence.clone()).collect::<Vec<_>>()
    };
    let two = [("a".to_string(), 8192), ("b".to_string(), 8192)];
    assert!(fires(&two, Some(32600.0))[0].contains("16,384 MiB"));
    assert!(fires(&two, Some(65000.0)).is_empty());
    assert!(fires(&two, None).is_empty());
    assert!(fires(&[("a".into(), -1)], Some(65000.0))[0].contains("without any limit"));
    assert!(fires(&[], Some(65000.0)).is_empty());
}

#[test]
fn the_worst_comes_first() {
    let mut s = healthy();
    s.watched[0].up = true;
    s.watched[0].llama = true;
    s.models[0].vram_shared_mib = Some(900.0);
    assert_eq!(keys(&look(&s, &[], None)), ["spill", "watched_sharing"]);
}

#[test]
fn the_speed_limit_is_only_given_where_it_holds() {
    let size = Some(7_500_000_000);
    let l = speed_limit(
        Some(912.0),
        r"D:\models\MN-12B-Mag-Mell-R1-Q4_K_M.gguf",
        size,
        78.0,
    )
    .unwrap();
    assert!(
        (l.limit_tps - 121.6).abs() < 0.01 && (l.percent - 64.1).abs() < 0.1,
        "{l:?}"
    );
    for whole in [
        "Llama-3.1-8B-Q4_K_M.gguf",
        "Qwen2.5-1.5B.gguf",
        "D:/moe-tests/phi-4-mini.gguf",
        "LFM2-1.2B-Extract.gguf",
        "DeepSeek-R1-Distill-Qwen-7B.gguf",
    ] {
        assert!(
            speed_limit(Some(912.0), whole, size, 78.0).is_some(),
            "{whole}"
        );
    }
    for part in [
        "gemma-4-E2B-it-Q4_K_M.gguf",
        "google_gemma-4-E4B-it-Q4_K_M.gguf",
        "Mixtral-8x7B.gguf",
        "Qwen3-30B-A3B.gguf",
        "gpt-oss-20b.gguf",
        "my-MoE.gguf",
    ] {
        assert!(
            speed_limit(Some(912.0), part, size, 78.0).is_none(),
            "{part}"
        );
    }
    assert!(speed_limit(None, "a.gguf", size, 78.0).is_none());
    assert!(speed_limit(Some(912.0), "a.gguf", None, 78.0).is_none());
    assert!(speed_limit(Some(912.0), "a.gguf", Some(0), 78.0).is_none());
    assert!(
        speed_limit(Some(912.0), "a.gguf", size, 0.0).is_none(),
        "no call yet"
    );
    assert!(
        speed_limit(Some(912.0), "a.gguf", size, 200.0).is_none(),
        "faster than the limit: it does not apply"
    );
}

#[test]
fn reuse_advice_fits_the_numbers() {
    let m = |calls, new, reused| {
        reuse_advice(&ModelSummary {
            calls,
            prompt_tokens: new,
            reused_tokens: reused,
            ..Default::default()
        })
    };
    assert!(m(0, 0, 0).contains("nothing to say"));
    assert!(m(2, 9000, 0).contains("too few"));
    assert!(m(100, 90_000, 1000).contains("put fixed instructions first"));
    assert!(m(100, 600_000, 400_000).contains("below the fixed instructions"));
    assert!(m(100, 100_000, 900_000).contains("90%"));
    assert!(m(100, 9_000, 0).contains("short"));
}
