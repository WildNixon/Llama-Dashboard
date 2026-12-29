//! What the state means, in words. Pure, so each sentence can be tested without a browser.
use crate::fmt;
use crate::fmt::{percent, short};
use dash_types::*;

/// Why nothing can be done with something the user chose that has since gone from its file.
pub fn gone(what: &str) -> String {
    format!("{what} is not there now. Put it back in its file, or choose another.")
}

/// Why nothing about profiles can be pressed while one is being set up.
pub fn being_set_up(profile: &str) -> String {
    format!("{profile} is being set up. Press Stop server to end that.")
}

/// A look (`pill` class) and a word. The word alone must be enough.
pub type Badge = (&'static str, String);

pub fn phase(p: Phase) -> Badge {
    match p {
        Phase::Stopped => ("off", "Server stopped".into()),
        Phase::Starting => ("moving", "Server starting".into()),
        Phase::Running => ("good", "Server running".into()),
        Phase::Stopping => ("moving", "Server stopping".into()),
        Phase::Crashed => ("bad", "Server stopped unexpectedly".into()),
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
pub fn some_speed(tps: f64) -> Option<String> {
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
    some_speed(s.tps).unwrap_or_else(|| "speed not known yet".into())
}

/// How a slot's context is filled: reused, new prompt, written, free. The four always add up to its context.
pub fn parts(s: &Slot) -> [u64; 4] {
    let used = s.ctx_used.min(s.n_ctx);
    let cached = s.cached.min(used);
    let written = s.decoded.min(used - cached);
    [cached, used - cached - written, written, s.n_ctx - used]
}

/// The call's own settings, as far as the server tells them.
pub fn params(p: &SlotParams, task: Option<i64>) -> String {
    let two = |name: &str, v: Option<f64>| v.map(|v| format!("{name} {v:.2}"));
    let bits = [
        task.map(|t| format!("task {t}")),
        two("temperature", p.temperature),
        two("top-p", p.top_p),
        two("min-p", p.min_p),
        p.top_k.map(|k| format!("top-k {k}")),
        two("repeat penalty", p.repeat_penalty),
        p.n_predict.map(|n| match u64::try_from(n) {
            Ok(n) => format!("limit {} tokens", fmt::count(n)),
            Err(_) => "no output limit".into(),
        }),
    ];
    bits.into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

/// "was writing" for a reading that is old.
pub fn past(word: &str) -> String {
    let mut c = word.chars();
    let first = c.next().map(|f| f.to_lowercase().to_string());
    format!("was {}{}", first.unwrap_or_default(), c.as_str())
}

/// The middle one, or the mean of the middle two.
pub fn median(values: &[f64]) -> Option<f64> {
    let mut v = values.to_vec();
    v.sort_by(f64::total_cmp);
    let m = v.len() / 2;
    match v.len() {
        0 => None,
        n if n % 2 == 1 => Some(v[m]),
        _ => Some((v[m - 1] + v[m]) / 2.0),
    }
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
        Activity::Idle => ("quiet", "Idle".into()),
        Activity::Generating => ("busy", "Writing".into()),
        Activity::NotAnswering => ("bad", "Not answering".into()),
        Activity::Reading => (
            "read",
            share.map_or("Reading prompt".into(), |p| {
                format!("Reading prompt {}", percent(p))
            }),
        ),
    }
}

pub fn model(m: &Model) -> Badge {
    match m.status.as_str() {
        "loaded" => match activity(m.activity, m.stats.as_ref()) {
            // "Idle" says too little in a list of files: it has to say that the model is in memory.
            Activity::Idle => ("good", "Loaded".into()),
            a => doing(a, reading_share(m.stats.as_ref())),
        },
        "loading" => (
            "moving",
            m.load_progress
                .map_or("Loading".into(), |p| format!("Loading {}", percent(p))),
        ),
        "unloading" => ("moving", "Unloading".into()),
        "failed" => (
            "bad",
            format!(
                "Failed (exit {})",
                m.exit_code.map_or("?".into(), |c| c.to_string())
            ),
        ),
        "unloaded" if m.missing => ("bad", "File missing".into()),
        "unloaded" => ("off", "Not loaded".into()),
        other => ("off", other.into()),
    }
}

pub fn watched(w: &Watched) -> Badge {
    match (w.up, w.llama) {
        (false, _) => ("off", "Off".into()),
        (true, false) => ("bad", "Other program".into()),
        // The slots are the last ones read. A server that is reading a prompt may not tell them.
        (true, true) if w.note.is_empty() && w.stats.as_ref().is_some_and(|s| !s.slots_ok) => {
            ("quiet", "On, activity not known".into())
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
        LeaseStatus::Free => ("off", "Free".into()),
        LeaseStatus::Queued => ("quiet", "Waiting for the card".into()),
        LeaseStatus::NeedsAllow => ("read", "Needs your Allow".into()),
        LeaseStatus::Preparing => ("moving", "Setting up".into()),
        LeaseStatus::Active => ("good", "Holds the card".into()),
        LeaseStatus::Refused => ("off", "Refused".into()),
        LeaseStatus::Released => ("off", "Released".into()),
        LeaseStatus::Expired => ("off", "Expired".into()),
        LeaseStatus::Failed => ("bad", "Failed".into()),
    }
}

pub fn run(s: RunStatus) -> Badge {
    match s {
        RunStatus::Active => ("busy", "In progress".into()),
        RunStatus::Finished => ("good", "Finished".into()),
        RunStatus::Failed => ("bad", "Failed".into()),
        RunStatus::Abandoned => ("bad", "Abandoned".into()),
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
    n.map_or("shared".into(), |n| n.to_string())
}

pub fn slot_count(n: Option<impl Into<u64>>) -> String {
    n.map_or("shared slots".into(), |n| {
        fmt::plural(n.into() as usize, "slot", "slots")
    })
}

pub fn project_name(s: &State, id: &str) -> String {
    s.projects
        .iter()
        .find(|p| p.id == id)
        .map_or(id, |p| if p.name.is_empty() { id } else { &p.name })
        .to_owned()
}

/// The profile that is set up.
pub fn active(s: &State) -> Option<String> {
    let p = &s.profile;
    meant(s, p.active.as_deref(), p.active_project.as_deref())
}

/// A profile's name, with its project when the name alone would fit two.
pub fn profile_name(s: &State, project: Option<&str>, name: &str) -> String {
    let twice = s.profile.names.iter().filter(|p| p.name == name).count() > 1;
    match project {
        Some(id) if twice => format!("{name} ({})", project_name(s, id)),
        _ => name.to_owned(),
    }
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
/// so the project is told beside it. Without that it is the one that holds the card or has the run, or else None.
pub fn meant(s: &State, named: Option<&str>, project: Option<&str>) -> Option<String> {
    let named = named?;
    let all = &s.profile.names;
    if let Some(project) = project {
        let mine = all.iter().find(|p| p.name == named && p.project == project);
        return mine.map(profile_key);
    }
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
            ["Idle", "Reading prompt", "Writing", "Not answering"]
        );
        assert_eq!(doing(Activity::Reading, Some(0.43)).1, "Reading prompt 43%");
    }

    #[test]
    fn a_silent_model_is_never_called_loaded_or_idle() {
        let mut m = Model {
            status: "loaded".into(),
            activity: Some(Activity::NotAnswering),
            ..Default::default()
        };
        assert_eq!(model(&m), ("bad", "Not answering".into()));
        m.activity = Some(Activity::Idle);
        assert_eq!(model(&m), ("good", "Loaded".into()));
        assert_eq!(past("Not answering"), "was not answering");
    }

    #[test]
    fn the_context_bar_adds_up() {
        let slot = |n_ctx, ctx_used, decoded, cached| Slot {
            n_ctx,
            ctx_used,
            decoded,
            cached,
            ..Default::default()
        };
        assert_eq!(parts(&slot(100, 60, 20, 30)), [30, 10, 20, 40]);
        assert_eq!(parts(&slot(100, 20, 50, 30)), [20, 0, 0, 80]);
        for (n, used, out, cached) in [(100, 130, 7, 3), (0, 0, 0, 5), (64, 64, 64, 0)] {
            assert_eq!(parts(&slot(n, used, out, cached)).iter().sum::<u64>(), n);
        }
        assert_eq!(median(&[3.0, 1.0, 2.0]), Some(2.0));
        assert_eq!(median(&[4.0, 1.0]), Some(2.5));
        assert_eq!(median(&[]), None);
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
        assert_eq!(meant(&s, None, None), None);
        assert_eq!(meant(&s, Some("q"), None).as_deref(), Some("two/q"));
        assert_eq!(meant(&s, Some("one/p"), None).as_deref(), Some("one/p"));
        assert_eq!(meant(&s, Some("p"), None), None, "either of two");
        s.run = Some(Run {
            project: "one".into(),
            profile: "p".into(),
            ..Default::default()
        });
        assert_eq!(meant(&s, Some("p"), None).as_deref(), Some("one/p"));
        s.lease.holder = Some(Lease {
            project: "two".into(),
            profile: "p".into(),
            ..Default::default()
        });
        assert_eq!(meant(&s, Some("p"), None).as_deref(), Some("two/p"));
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
            "speed not known yet"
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
