//! Logs of the two real builds, with the calls that are in them. `*-hard.log` has every way a call can end that could be
//! provoked: refused, truncated, cancelled while waiting, reading and writing, batches, copies, unloading at work.
//! `*-full.log`: more tokens than the slots share, where b9524 fails the calls and b13681 pauses them. `*-draft.log`: one
//! model without a router, with speculative decoding. The expected calls were checked by hand against the servers' own answers. `BLESS=1` writes them again.
use dash_engine::log::{LogCall, LogEvent, LogParser};
use dash_types::CallStatus;
use std::{collections::BTreeSet, path::PathBuf};

const FILES: [&str; 8] = [
    "b9524",
    "b13681",
    "b9524-hard",
    "b13681-hard",
    "b9524-full",
    "b13681-full",
    "b9524-draft",
    "b13681-draft",
];

fn path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/logs")
        .join(name)
}

fn bytes(name: &str) -> Vec<u8> {
    std::fs::read(path(&format!("{name}.log"))).unwrap()
}

fn calls(events: &[LogEvent]) -> Vec<&LogCall> {
    events
        .iter()
        .filter_map(|e| match e {
            LogEvent::Call(c) => Some(c),
            _ => None,
        })
        .collect()
}

/// One line for each event. The time is relative to the server's start, so that it does not depend on the time zone.
fn describe(events: &[LogEvent]) -> String {
    let mut out = String::new();
    let mut start = 0.0;
    for event in events {
        out += &match event {
            LogEvent::ServerStart { at } => {
                start = *at;
                "server start".to_string()
            }
            LogEvent::Spawn { model, port, at } => {
                format!("spawn {model} {port} at {:.1}", at.unwrap() - start)
            }
            LogEvent::Progress {
                model,
                task,
                progress,
            } => format!("progress {model} {task} {progress}"),
            LogEvent::Call(c) => format!(
                "call {} {} task {} slot {:?} at {} {:?} new {} in {} ms, reused {}, out {} in {} ms, draft {:?}/{:?}, {}",
                c.model,
                c.port.map_or("-".into(), |p| p.to_string()),
                c.task,
                c.slot,
                c.ended.map_or("-".into(), |t| format!("{:.1}", t - start)),
                c.status,
                c.prompt_tokens,
                c.prompt_ms,
                c.reused_tokens,
                c.out_tokens,
                c.gen_ms,
                c.draft_accepted,
                c.draft_tokens,
                c.reason.as_deref().unwrap_or("-")
            ),
        };
        out.push('\n');
    }
    out
}

#[test]
fn every_call_in_the_real_logs() {
    for name in FILES {
        let mut parser = LogParser::new(0);
        let events = parser.push(&bytes(name));
        assert!(parser.format_known(), "{name}");
        let got = describe(&events);
        let expected = path(&format!("{name}.calls.txt"));
        if std::env::var_os("BLESS").is_some() {
            std::fs::write(&expected, &got).unwrap();
        }
        let want = std::fs::read_to_string(&expected)
            .unwrap()
            .replace("\r\n", "\n");
        for (line, (got, want)) in got.lines().zip(want.lines()).enumerate() {
            assert_eq!(got, want, "{name} line {}", line + 1);
        }
        assert_eq!(got.lines().count(), want.lines().count(), "{name}");

        let calls = calls(&events);
        let offsets: BTreeSet<u64> = calls.iter().map(|c| c.offset).collect();
        assert_eq!(
            offsets.len(),
            calls.len(),
            "{name}: every call has a place of its own"
        );
    }
}

struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

/// Pushes `data` in pieces of up to `most` bytes, and now and then goes on with a parser restored from its saved state.
fn in_pieces(data: &[u8], most: usize, random: &mut Random) -> Vec<LogEvent> {
    let mut parser = LogParser::new(0);
    let mut events = Vec::new();
    let mut at = 0;
    while at < data.len() {
        let end = (at + 1 + random.below(most)).min(data.len());
        events.extend(parser.push(&data[at..end]));
        at = end;
        if random.below(20) == 0 {
            let saved = serde_json::to_string(&parser.save()).unwrap();
            parser = LogParser::restore(&serde_json::from_str(&saved).unwrap()).unwrap();
            at = parser.resume_offset() as usize;
        }
    }
    events
}

#[test]
fn pieces_and_restarts_make_no_difference() {
    let mut random = Random(0x9e37_79b9_7f4a_7c15);
    for name in FILES {
        let data = bytes(name);
        let whole = LogParser::new(0).push(&data);
        assert!(!calls(&whole).is_empty());
        for most in [7, 100, 1000, 5000, 20_000] {
            // Restarting goes back to the start of a line, so tiny pieces with restarts would never get past a long one.
            let most = if most == 7 { 400 } else { most };
            assert_eq!(
                in_pieces(&data, most, &mut random),
                whole,
                "{name} in pieces of {most}"
            );
        }
        let mut parser = LogParser::new(0);
        let single: Vec<LogEvent> = data.chunks(1).flat_map(|b| parser.push(b)).collect();
        assert_eq!(single, whole, "{name} byte by byte");
        let crlf = String::from_utf8_lossy(&data).replace('\n', "\r\n");
        assert_eq!(
            describe(&LogParser::new(0).push(crlf.as_bytes())),
            describe(&whole),
            "{name} with CRLF"
        );
    }
}

#[test]
fn garbage_never_panics_and_gives_the_same_in_pieces() {
    let mut random = Random(42);
    let logs = FILES.map(bytes);
    for round in 0..150 {
        let mut data = logs[round % logs.len()].clone();
        for _ in 0..1 + random.below(300) {
            let at = random.below(data.len());
            match random.below(4) {
                0 => data[at] = random.below(256) as u8,
                1 => data.insert(at, b"\n[|=]:. -9\xff"[random.below(11)]),
                2 => {
                    // A lost or repeated part, as after a full disk or two writers.
                    let end = (at + random.below(200)).min(data.len());
                    data.drain(at..end);
                }
                _ => {
                    let from = random.below(data.len());
                    let part = data[from..(from + random.below(200)).min(data.len())].to_vec();
                    data.splice(at..at, part);
                }
            }
        }
        let whole = LogParser::new(0).push(&data);
        assert_eq!(in_pieces(&data, 3000, &mut random), whole, "round {round}");
        // One event for each task of each process.
        let mut offsets = BTreeSet::new();
        for call in calls(&whole) {
            assert!(offsets.insert(call.offset), "round {round}: {call:?}");
        }
    }
    let noise: Vec<u8> = (0..300_000).map(|_| random.below(256) as u8).collect();
    assert_eq!(LogParser::new(0).push(&noise), []);
}

#[test]
fn reading_from_the_middle_invents_nothing() {
    for name in FILES {
        let data = bytes(name);
        let whole = LogParser::new(0).push(&data);
        let known: BTreeSet<(i64, u64)> =
            calls(&whole).iter().map(|c| (c.task, c.offset)).collect();
        for start in (0..data.len()).step_by(101).skip(1) {
            // A reader starts at a line; the size of the file before it is known.
            let Some(line) = data[start..].iter().position(|b| *b == b'\n') else {
                break;
            };
            let start = start + line + 1;
            let events = LogParser::new(start as u64).push(&data[start..]);
            for call in calls(&events) {
                assert!(
                    known.contains(&(call.task, call.offset)),
                    "{name} from {start}: {call:?}"
                );
            }
        }
    }
}

const START: &str = "===== dashboard start 2026-06-15 12:00:00 =====\n";

fn read(text: &str) -> Vec<LogEvent> {
    LogParser::new(0).push(text.as_bytes())
}

fn call(port: u16, task: i64, new: u64, out: u64, held: u64) -> String {
    format!(
        "[{port}] 0.01.000.000 I slot launch_slot_: id  0 | task {task} | processing task, is_child = 0\n\
         [{port}] 0.02.000.000 I slot print_timing: id  0 | task {task} | prompt eval time =      10.50 ms / {new:>5} tokens (    1.00 ms per token,  1000.00 tokens per second)\n\
         [{port}] 0.02.000.000 I slot print_timing: id  0 | task {task} |        eval time =     200.25 ms / {out:>5} tokens (    1.00 ms per token,  1000.00 tokens per second)\n\
         [{port}] 0.02.500.000 I slot      release: id  0 | task {task} | stop processing: n_tokens = {held}, truncated = 0\n"
    )
}

fn spawn(model: &str, port: u16, clock: &str) -> String {
    format!(
        "{clock} I srv          load: spawning server instance with name={model} on port {port}\n"
    )
}

#[test]
fn a_model_loaded_again_starts_its_tasks_from_zero() {
    // On a new port, then on the same port, then after the server itself was started again.
    let text = START.to_string()
        + &spawn("m", 5001, "0.10.000.000")
        + &call(5001, 0, 10, 5, 14)
        + "0.20.000.000 I srv    operator(): instance name=m exited with status 0\n"
        + &spawn("m", 5002, "0.30.000.000")
        + &call(5002, 0, 10, 5, 20)
        + &spawn("m", 5002, "0.40.000.000")
        + &call(5002, 0, 10, 5, 14)
        + START
        + &spawn("other", 5002, "0.10.000.000")
        + &call(5002, 0, 1, 5, 14);
    let events = read(&text);
    let calls = calls(&events);
    assert_eq!(calls.len(), 4);
    assert_eq!(
        calls.iter().map(|c| c.reused_tokens).collect::<Vec<_>>(),
        [0, 6, 0, 9]
    );
    assert_eq!(calls[3].model, "other");
    assert!(
        calls
            .iter()
            .all(|c| c.status == CallStatus::Ok && c.gen_ms == 200.25)
    );
    // The start line, the router's clock at the spawn, the model's own clock.
    let LogEvent::ServerStart { at } = events[0] else {
        panic!()
    };
    let times: Vec<f64> = calls.iter().map(|c| c.ended.unwrap() - at).collect();
    assert_eq!(times, [12.5, 32.5, 42.5, 12.5]);
}

#[test]
fn a_crash_ends_what_was_running() {
    let running = call(5001, 3, 10, 5, 14).lines().next().unwrap().to_string() + "\n";
    let start = START.to_string() + &spawn("m", 5001, "0.10.000.000") + &running;
    for end in [
        "0.20.000.000 I srv    operator(): instance name=m exited with status -1073741819\n"
            .to_string(),
        START.to_string(),
        spawn("m", 5001, "0.20.000.000"),
    ] {
        let events = read(&(start.clone() + &end));
        let calls = calls(&events);
        assert_eq!(calls.len(), 1, "{end}");
        assert_eq!((calls[0].task, calls[0].status), (3, CallStatus::Error));
        assert!(calls[0].reason.is_some());
    }
    assert!(calls(&read(&start)).is_empty(), "still running");
}

#[test]
fn a_single_model_without_a_router() {
    let text = call(1, 0, 10, 5, 14).replace("[1] ", "");
    let load = "0.00.100.000 I srv    load_model: loading model 'C:\\models\\Qwen 3.gguf'\n";
    let again = load.to_string() + &text;
    let events = read(&(START.to_string() + &again + &again));
    let calls = calls(&events);
    assert_eq!(calls.len(), 2);
    assert_eq!((calls[0].model.as_str(), calls[0].port), ("Qwen 3", None));
    assert!(calls[0].ended.is_some());
    let unknown_start = LogParser::new(0).push(again.as_bytes());
    let LogEvent::Call(call) = &unknown_start[0] else {
        panic!()
    };
    assert_eq!(call.ended, None, "no time is better than a wrong one");
}

#[test]
fn draft_numbers_embeddings_and_colours() {
    let text = START.to_string() + &spawn("m", 5001, "0.10.000.000") + &call(5001, 0, 10, 5, 14);
    let draft = "[5001] 0.02.000.000 I slot print_timing: id  0 | task 0 | draft acceptance = 0.60000 (    3 accepted /     5 generated)\n";
    let release = "[5001] 0.02.500.000";
    let events = read(&text.replace(release, &format!("{draft}{release}")));
    assert_eq!(
        (
            calls(&events)[0].draft_tokens,
            calls(&events)[0].draft_accepted
        ),
        (Some(5), Some(3))
    );
    let coloured = text
        .replace("[5001] ", "\x1b[34m[5001] ")
        .replace('\n', "\x1b[0m\n");
    assert_eq!(calls(&read(&coloured)).len(), 1);

    let lines: Vec<&str> = text
        .lines()
        .filter(|l| !l.contains("print_timing"))
        .collect();
    let events = read(&(lines.join("\n") + "\n"));
    let call = calls(&events)[0];
    assert_eq!(
        (call.status, call.prompt_tokens, call.out_tokens),
        (CallStatus::Ok, 14, 0)
    );
}

#[test]
fn a_new_format_is_noticed() {
    let mut parser = LogParser::new(0);
    parser.push(START.as_bytes());
    assert!(parser.format_known(), "nothing has happened yet");
    for task in 0..10 {
        let line =
            format!("[5001] 0.02.000.000 I slot finish: slot=0 task={task} prompt=10 output=5\n");
        parser.push(line.as_bytes());
    }
    assert!(!parser.format_known());
    parser.push(call(5001, 11, 10, 5, 14).as_bytes());
    assert!(parser.format_known());
}

#[test]
fn a_damaged_saved_state_is_an_error() {
    assert!(LogParser::restore(&serde_json::json!({})).is_err());
    assert!(
        LogParser::restore(&serde_json::json!({"offset": 5, "state": {"processes": 7}})).is_err()
    );
}

/// A call that broke off has no timing lines, so 0 tokens would be a lie. One that never got a slot used none.
#[test]
fn counts_that_the_log_does_not_have_are_not_known() {
    let mut unknown = 0;
    for name in FILES {
        for c in calls(&LogParser::new(0).push(&bytes(name))) {
            let waited = c.reason.as_deref().is_some_and(|r| r.ends_with("waited"));
            let broke_off = matches!(c.status, CallStatus::Cancelled | CallStatus::Error);
            assert_eq!(c.tokens_known, !broke_off || waited, "{name}: {c:?}");
            unknown += usize::from(!c.tokens_known);
        }
    }
    assert!(unknown >= 9, "{unknown}");
}
