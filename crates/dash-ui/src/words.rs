//! What the state means, in words. Pure, so each sentence can be tested without a browser.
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
            Activity::Generating if speed > 0.0 => {
                format!("{} is generating at {} tok/s.", m.id, short(speed))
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

/// `active` and `applying` may come with or without the project.
pub fn is_profile(named: Option<&str>, key: &str) -> bool {
    named.is_some_and(|n| n == key || key.rsplit_once('/').is_some_and(|(_, bare)| bare == n))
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
        assert!(is_profile(Some("e2b"), "novel/e2b"));
        assert!(is_profile(Some("novel/e2b"), "novel/e2b"));
        assert!(!is_profile(Some("other/e2b"), "novel/e2b"));
        assert!(!is_profile(None, "novel/e2b"));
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
