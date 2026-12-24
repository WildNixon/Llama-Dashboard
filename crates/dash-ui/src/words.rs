//! What the state means, in words. Pure, so each sentence can be tested without a browser.
use crate::fmt;
use crate::fmt::{clock, percent, plural, short, span};
use dash_types::*;

/// A look (`pill` class) and a word. The word alone must be enough.
pub type Badge = (&'static str, String);

pub fn phase(p: Phase) -> Badge {
    match p {
        Phase::Stopped => ("off", "stopped".into()),
        Phase::Starting => ("moving", "starting".into()),
        Phase::Running => ("good", "running".into()),
        Phase::Stopping => ("moving", "stopping".into()),
        Phase::Crashed => ("bad", "stopped unexpectedly".into()),
    }
}

/// Builds that do not say what a slot does still give the number of busy slots.
pub fn activity(stated: Option<Activity>, stats: Option<&Stats>) -> Activity {
    stated.unwrap_or(match stats {
        Some(s) if s.busy > 0 => {
            s.slots
                .iter()
                .find(|s| s.busy)
                .map_or(Activity::Generating, |s| match s.activity {
                    Activity::Idle => Activity::Generating,
                    a => a,
                })
        }
        _ => Activity::Idle,
    })
}

/// A speed to show while something works, which is never 0.
fn some_speed(tps: f64) -> Option<String> {
    (tps >= 0.005).then(|| format!("{} tok/s", short(tps)))
}

/// What a busy server puts out right now: a speed, or why there is none.
pub fn output_now(s: &Stats) -> String {
    let busy = || s.slots.iter().filter(|s| s.busy);
    some_speed(s.tps_live).unwrap_or_else(|| {
        if busy().any(|s| s.decoded > 0 && s.activity != Activity::Reading) {
            "speed not known yet"
        } else if busy().any(|s| s.activity == Activity::Reading) {
            "reading its prompt"
        } else {
            "no output yet"
        }
        .to_owned()
    })
}

/// The same for one slot that writes.
pub fn slot_output(s: &Slot) -> String {
    if s.decoded == 0 {
        return "no output yet".into();
    }
    let speed = some_speed(s.tps).unwrap_or_else(|| "speed not known yet".into());
    format!("{} tok · {speed}", fmt::count(s.decoded))
}

fn reading_share(stats: Option<&Stats>) -> Option<f64> {
    stats?
        .slots
        .iter()
        .filter(|s| s.activity == Activity::Reading)
        .find_map(|s| s.prompt_progress)
}

pub fn doing(a: Activity, share: Option<f64>) -> Badge {
    match a {
        Activity::Idle => ("quiet", "idle".into()),
        Activity::Generating => ("busy", "generating".into()),
        Activity::NotAnswering => ("bad", "not answering".into()),
        Activity::Reading => (
            "read",
            share.map_or("reading prompt".into(), |p| {
                format!("reading prompt {}", percent(p))
            }),
        ),
    }
}

pub fn model(m: &Model) -> Badge {
    match m.status.as_str() {
        "loaded" => doing(
            activity(m.activity, m.stats.as_ref()),
            reading_share(m.stats.as_ref()),
        ),
        "loading" => (
            "moving",
            m.load_progress
                .map_or("loading".into(), |p| format!("loading {}", percent(p))),
        ),
        "unloading" => ("moving", "unloading".into()),
        "failed" => (
            "bad",
            format!(
                "failed (exit {})",
                m.exit_code.map_or("?".into(), |c| c.to_string())
            ),
        ),
        "unloaded" if m.missing => ("bad", "file missing".into()),
        other => ("off", other.into()),
    }
}

pub fn watched(w: &Watched) -> Badge {
    match (w.up, w.llama) {
        (false, _) => ("off", "off".into()),
        (true, false) => ("bad", "other program".into()),
        // The slots are the last ones read. A server that is reading a prompt may not tell them.
        (true, true) if w.note.is_empty() && w.stats.as_ref().is_some_and(|s| !s.slots_ok) => {
            ("quiet", "on, activity not known".into())
        }
        (true, true) => {
            let a = match &w.stats {
                None if w.note == "not answering" => Activity::NotAnswering,
                s => activity(None, s.as_ref()),
            };
            doing(a, reading_share(w.stats.as_ref()))
        }
    }
}

pub fn lease(s: LeaseStatus) -> Badge {
    match s {
        LeaseStatus::Free => ("off", "free".into()),
        LeaseStatus::Queued => ("quiet", "waiting for the card".into()),
        LeaseStatus::NeedsAllow => ("read", "needs your Allow".into()),
        LeaseStatus::Preparing => ("moving", "setting up".into()),
        LeaseStatus::Active => ("good", "holds the card".into()),
        LeaseStatus::Refused => ("off", "refused".into()),
        LeaseStatus::Released => ("off", "released".into()),
        LeaseStatus::Expired => ("off", "expired".into()),
        LeaseStatus::Failed => ("bad", "failed".into()),
    }
}

pub fn run(s: RunStatus) -> Badge {
    match s {
        RunStatus::Active => ("busy", "in progress".into()),
        RunStatus::Finished => ("good", "finished".into()),
        RunStatus::Failed => ("bad", "failed".into()),
        RunStatus::Abandoned => ("bad", "abandoned".into()),
    }
}

pub fn call(s: CallStatus) -> Badge {
    match s {
        CallStatus::Ok => ("good", "ok".into()),
        CallStatus::Rejected => ("bad", "rejected".into()),
        CallStatus::Error => ("bad", "error".into()),
        CallStatus::Cancelled => ("off", "cancelled".into()),
        CallStatus::Truncated => ("read", "cut short".into()),
    }
}

pub const NOT_KNOWN: &str = "not known";

/// A call's token count, which is 0 and means nothing when it could not be read.
pub fn tokens(known: bool, n: u64) -> String {
    if known {
        fmt::count(n)
    } else {
        NOT_KNOWN.into()
    }
}

pub fn why_not_known(s: CallStatus) -> &'static str {
    if s == CallStatus::Cancelled {
        "Tokens not known: the client left before the end."
    } else {
        "Tokens not known: the call broke off before the end."
    }
}

/// What a run's speed and token sums leave out, or nothing.
pub fn left_out(unknown: u64) -> Option<String> {
    (unknown > 0).then(|| {
        format!(
            "Tokens not known for {}, left out of the speed",
            fmt::plural(unknown as usize, "call", "calls")
        )
    })
}

pub fn severity(s: Severity) -> Badge {
    match s {
        Severity::Info => ("quiet", "Note".into()),
        Severity::Warning => ("read", "Warning".into()),
        Severity::Problem => ("bad", "Problem".into()),
    }
}

pub fn slots(n: Option<u32>) -> String {
    n.map_or("auto".into(), |n| n.to_string())
}

pub fn project_name(s: &State, id: &str) -> String {
    s.projects
        .iter()
        .find(|p| p.id == id)
        .map_or(id, |p| if p.name.is_empty() { id } else { &p.name })
        .to_owned()
}

/// Is it working?
pub fn working(s: &State) -> Badge {
    let loaded = s.models.iter().filter(|m| m.status == "loaded").count();
    let silent = s
        .models
        .iter()
        .any(|m| m.status == "loaded" && m.activity == Some(Activity::NotAnswering));
    match s.server.phase {
        Phase::Crashed => {
            let why = if s.server.message.is_empty() { "" } else { " " };
            (
                "bad",
                format!(
                    "No. The server stopped unexpectedly.{why}{}",
                    s.server.message
                ),
            )
        }
        Phase::Stopped => ("off", "The server is stopped.".into()),
        Phase::Starting => ("moving", "Not yet. The server is starting.".into()),
        Phase::Stopping => ("moving", "The server is stopping.".into()),
        Phase::Running if s.server.responsive == Some(false) => (
            "bad",
            "No. The server process is running but not answering.".into(),
        ),
        Phase::Running if silent => ("bad", "Partly. A loaded model is not answering.".into()),
        Phase::Running if loaded == 0 => (
            "good",
            "Yes. The server is running, with no model loaded.".into(),
        ),
        Phase::Running => (
            "good",
            format!(
                "Yes. The server is running with {} loaded.",
                plural(loaded, "model", "models")
            ),
        ),
    }
}

/// What is it doing? One line per thing.
pub fn happening(s: &State) -> Vec<String> {
    let mut out = Vec::new();
    if !s.server.step.is_empty() {
        out.push(format!("{}.", s.server.step.trim_end_matches(['.', '…'])));
    }
    if let Some(b) = s
        .bench
        .as_ref()
        .filter(|b| b.status == BenchStatus::Running)
    {
        out.push(format!(
            "Speed test of {}: {} of {} done.",
            b.model, b.done, b.total
        ));
    }
    for m in s.models.iter().filter(|m| m.status == "loaded") {
        let speed = m.stats.as_ref().map_or(0.0, |s| s.tps_live);
        let (_, word) = model(m);
        out.push(match activity(m.activity, m.stats.as_ref()) {
            Activity::Reading => match reading_share(m.stats.as_ref()) {
                Some(p) => format!("{} is reading its prompt, {} done.", m.id, percent(p)),
                None => format!("{} is reading its prompt.", m.id),
            },
            Activity::Generating if some_speed(speed).is_some() => {
                format!(
                    "{} is generating at {}.",
                    m.id,
                    some_speed(speed).unwrap_or_default()
                )
            }
            _ => format!("{} is {word}.", m.id),
        });
    }
    if out.is_empty() {
        out.push("Nothing.".into());
    }
    out
}

/// Who holds the card, if anybody asked for it.
pub fn holder(s: &State, now: f64) -> Option<String> {
    let l = s
        .lease
        .holder
        .as_ref()
        .filter(|l| l.status != LeaseStatus::NeedsAllow)?;
    let verb = if l.status == LeaseStatus::Preparing {
        "is setting up"
    } else {
        "holds the card with"
    };
    Some(format!(
        "{} {verb} {}, for {}.",
        project_name(s, &l.project),
        l.profile,
        span(now - l.since)
    ))
}

/// How a profile is named to the API. The project makes it unique.
pub fn profile_key(p: &ProfileName) -> String {
    if p.project.is_empty() {
        p.name.clone()
    } else {
        format!("{}/{}", p.project, p.name)
    }
}

/// The key of the profile that `active` or `applying` means. They carry the bare name, which several projects may use:
/// then it is the one that holds the card or has the run. None when that does not settle it either.
pub fn meant(s: &State, named: Option<&str>) -> Option<String> {
    let named = named?;
    let all = &s.profile.names;
    if let Some(p) = all.iter().find(|p| profile_key(p) == named) {
        return Some(profile_key(p));
    }
    let same: Vec<_> = all.iter().filter(|p| p.name == named).collect();
    if let [only] = same.as_slice() {
        return Some(profile_key(only));
    }
    let holder = s.lease.holder.as_ref().map(|h| (&h.project, &h.profile));
    let run = s.run.as_ref().map(|r| (&r.project, &r.profile));
    let (project, _) = [holder, run]
        .into_iter()
        .flatten()
        .find(|(_, profile)| *profile == named)?;
    same.into_iter()
        .find(|p| p.project == *project)
        .map(profile_key)
}

pub fn stats_line(s: &Stats) -> String {
    format!("last reading {}", clock(s.read_at, true))
}

/// "cache-type-k = q8_0" lines as the speed test wants them.
pub fn parse_tests(text: &str) -> Result<Vec<BenchChange>, String> {
    let lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    lines
        .map(
            |l| match l.split_once('=').map(|(k, v)| (k.trim(), v.trim())) {
                Some((k, v)) if !k.is_empty() && !v.is_empty() => Ok(BenchChange {
                    setting: k.into(),
                    value: v.into(),
                }),
                _ => Err(format!(
                    "\"{l}\" is not a setting. Write one per line, like: cache-type-k = q8_0"
                )),
            },
        )
        .collect()
}

/// A whole number in range, or what to type instead.
pub fn whole(text: &str, what: &str, low: u64, high: u64) -> Result<u64, String> {
    match text.trim().parse::<u64>() {
        Ok(n) if (low..=high).contains(&n) => Ok(n),
        _ => Err(format!(
            "{what} must be a whole number from {low} to {high}."
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loaded(id: &str, a: Activity) -> Model {
        Model {
            id: id.into(),
            status: "loaded".into(),
            activity: Some(a),
            ..Default::default()
        }
    }

    #[test]
    fn each_activity_has_its_own_word() {
        let words: Vec<String> = [
            Activity::Idle,
            Activity::Reading,
            Activity::Generating,
            Activity::NotAnswering,
        ]
        .map(|a| doing(a, None).1)
        .into();
        assert_eq!(
            words,
            ["idle", "reading prompt", "generating", "not answering"]
        );
        assert_eq!(doing(Activity::Reading, Some(0.43)).1, "reading prompt 43%");
    }

    #[test]
    fn a_silent_model_is_never_called_working() {
        let mut s = State {
            models: vec![loaded("a", Activity::NotAnswering)],
            ..Default::default()
        };
        s.server.phase = Phase::Running;
        assert_eq!(working(&s).0, "bad");
        assert_eq!(happening(&s), ["a is not answering."]);
        s.server.responsive = Some(false);
        assert!(working(&s).1.contains("not answering"));
    }

    #[test]
    fn busy_slots_without_a_stated_activity_count_as_generating() {
        let stats = Stats {
            busy: 1,
            slots: vec![Slot {
                busy: true,
                ..Default::default()
            }],
            ..Default::default()
        };
        assert_eq!(activity(None, Some(&stats)), Activity::Generating);
        assert_eq!(activity(None, None), Activity::Idle);
    }

    #[test]
    fn profiles_match_with_and_without_their_project() {
        let mut s = State::default();
        let p = |project: &str, name: &str| ProfileName {
            project: project.into(),
            name: name.into(),
            ..Default::default()
        };
        s.profile.names = vec![p("one", "p"), p("two", "p"), p("two", "q")];
        assert_eq!(meant(&s, None), None);
        assert_eq!(meant(&s, Some("q")).as_deref(), Some("two/q"));
        assert_eq!(meant(&s, Some("one/p")).as_deref(), Some("one/p"));
        assert_eq!(meant(&s, Some("p")), None, "either of two");
        s.run = Some(Run {
            project: "one".into(),
            profile: "p".into(),
            ..Default::default()
        });
        assert_eq!(meant(&s, Some("p")).as_deref(), Some("one/p"));
        s.lease.holder = Some(Lease {
            project: "two".into(),
            profile: "p".into(),
            ..Default::default()
        });
        assert_eq!(meant(&s, Some("p")).as_deref(), Some("two/p"));
    }

    #[test]
    fn a_busy_server_never_says_zero_speed() {
        let slot = |activity, decoded| Slot {
            busy: true,
            activity,
            decoded,
            ..Default::default()
        };
        let says = |tps_live, slots| {
            output_now(&Stats {
                tps_live,
                slots,
                busy: 1,
                ..Default::default()
            })
        };
        assert_eq!(
            says(0.0, vec![slot(Activity::Reading, 0)]),
            "reading its prompt"
        );
        assert_eq!(
            says(0.0, vec![slot(Activity::Generating, 0)]),
            "no output yet"
        );
        assert_eq!(says(0.0, vec![]), "no output yet");
        assert_eq!(
            says(0.001, vec![slot(Activity::Generating, 9)]),
            "speed not known yet"
        );
        assert_eq!(says(0.2, vec![slot(Activity::Generating, 9)]), "0.20 tok/s");
        assert_eq!(slot_output(&slot(Activity::Generating, 0)), "no output yet");
        assert_eq!(
            slot_output(&slot(Activity::Generating, 9)),
            "9 tok · speed not known yet"
        );
    }

    #[test]
    fn typed_numbers_and_tests_are_checked() {
        assert_eq!(whole(" 8192 ", "Context", 512, 262144), Ok(8192));
        assert!(whole("8192.5", "Context", 512, 262144).is_err());
        assert!(
            whole("-1", "Context", 512, 262144)
                .unwrap_err()
                .contains("512 to 262144")
        );
        assert_eq!(parse_tests("a = 1\n\n b=2").unwrap().len(), 2);
        assert!(parse_tests("nonsense").unwrap_err().contains("nonsense"));
    }
}
