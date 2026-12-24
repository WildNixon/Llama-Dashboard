//! Charts of stored readings, past runs, and two runs side by side.
use crate::{
    app::*,
    chart::{Chart, Limit},
    fmt,
    parts::*,
    words,
};
use dash_types::*;
use leptos::prelude::*;
use serde::Deserialize;

/// Metric, title, what it means.
const CHARTS: [(&str, &str, &str); 11] = [
    (
        "tps",
        "Output speed",
        "Tokens written per second. Higher is better.",
    ),
    (
        "speed_limit_pct",
        "Speed, as a share of the limit",
        "Percent of the most this card's memory speed allows. A sudden drop often means a spill.",
    ),
    (
        "prompt_tps",
        "Prompt speed",
        "Prompt tokens read per second. Higher is better.",
    ),
    (
        "ttft_p50",
        "First token, typical",
        "Half of the calls started to answer sooner than this. Lower is better.",
    ),
    (
        "ttft_p95",
        "First token, slowest",
        "One call in twenty waited longer than this. Lower is better.",
    ),
    ("vram", "Card memory", "Memory in use on the graphics card."),
    (
        "spill",
        "Spilled memory",
        "Model memory that did not fit on the card. Anything but zero is slow.",
    ),
    (
        "ctx_used",
        "Context used",
        "Tokens held by the fullest slot.",
    ),
    ("gpu_util", "Card load", "How busy the graphics card was."),
    ("gpu_temp", "Card heat", "Temperature of the graphics card."),
    ("calls", "Calls", "Calls that ended, in each step of time."),
];

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
struct Runs {
    runs: Vec<Run>,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
struct Reuse {
    models: Vec<ReuseRow>,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
struct ReuseRow {
    model: String,
    calls: u64,
    prompt_tokens: u64,
    reused_tokens: u64,
    reuse_pct: Option<f64>,
    advice: Option<String>,
}

fn run_words(r: &Run) -> String {
    let name = if r.name.is_empty() {
        r.profile.clone()
    } else {
        r.name.clone()
    };
    format!("{} · {name} · {}", r.id, fmt::stamp(r.started))
}

#[component]
pub fn HistoryView() -> impl IntoView {
    let app = app();
    let range = RwSignal::new("6".to_owned());
    let model = RwSignal::new(String::new());
    // Charts that end now move on every half minute.
    let turn = Memo::new(move |_| (app.now.get() / 30.0) as u64);
    let run_now = app.pick(|s| s.run.as_ref().map(|r| (r.id, r.status)));
    let runs = fetched::<Runs>(
        || Some("/api/runs?n=50".into()),
        move || {
            run_now.get();
            turn.get()
        },
    );
    let ranges = Memo::new(move |_| {
        let mut all: Vec<(String, String)> = [
            ("1", "Last hour"),
            ("6", "Last 6 hours"),
            ("12", "Last 12 hours"),
            ("24", "Last 24 hours"),
            ("168", "Last 7 days"),
            ("720", "Last 30 days"),
        ]
        .map(|(v, w)| (v.to_owned(), w.to_owned()))
        .into();
        runs.data.with(|r| {
            all.extend(
                r.iter()
                    .flat_map(|r| &r.runs)
                    .map(|r| (format!("run:{}", r.id), format!("Run {}", run_words(r)))),
            )
        });
        all
    });
    let models = app.pick(|s| {
        std::iter::once((String::new(), "All models".to_owned()))
            .chain(s.models.iter().map(|m| (m.id.clone(), m.id.clone())))
            .collect::<Vec<_>>()
    });
    let window = Memo::new(move |_| {
        let chosen = range.get();
        if let Some(id) = chosen.strip_prefix("run:") {
            let run = runs.data.with(|r| {
                r.iter()
                    .flat_map(|r| &r.runs)
                    .find(|r| r.id.to_string() == id)
                    .cloned()
            });
            let (from, to) = run.map_or((0.0, None), |r| (r.started, r.ended));
            let to = to.unwrap_or_else(|| (turn.get() * 30 + 30) as f64);
            return format!("from={from}&to={to}&run={id}");
        }
        let hours: f64 = chosen.parse().unwrap_or(6.0);
        let to = (turn.get() * 30 + 30) as f64;
        format!("from={}&to={to}", to - hours * 3600.0)
    });
    let card = app.pick(|s| {
        s.gpu
            .as_ref()
            .and_then(|g| g.first())
            .and_then(|g| g.total_mib)
    });
    let charts = CHARTS.map(|(metric, title, about)| {
        let path = move || {
            let m = model.get();
            let only = if m.is_empty() {
                String::new()
            } else {
                format!("&model={}", fmt::url(&m))
            };
            Some(format!(
                "/api/history?metric={metric}&{}{only}&points=300",
                window.get()
            ))
        };
        let data = fetched::<History>(path, || 0);
        let limit = Signal::derive(move || -> Limit {
            if metric == "vram" {
                card.get().map(|c| ("card holds", c))
            } else {
                None
            }
        });
        view! { <Chart title=title about=about metric=metric from=data limit=limit /> }
    });
    view! {
        <section aria-labelledby="h-history">
            <h2 id="h-history">"History"</h2>
            <div class="row filters">
                <Choice label="Time" name="range" value=range options=ranges />
                <Choice label="Model" name="model" value=model options=models />
            </div>
            <div class="charts">{charts}</div>
        </section>
        <RunList runs=runs />
        <CompareRuns runs=runs />
        <ReuseTable />
    }
}

#[component]
fn RunList(runs: Fetched<Runs>) -> impl IntoView {
    let app = app();
    let list = Memo::new(move |_| {
        runs.data.with(|r| {
            let mut all = r.as_ref().map_or(vec![], |r| r.runs.clone());
            all.sort_by_key(|r| std::cmp::Reverse(r.id));
            all
        })
    });
    let row = move |r: Run| {
        let s = r.summary;
        let not_ok = s.calls.saturating_sub(s.ok);
        let (id, ended, started) = (r.id, r.ended, r.started);
        let project = app.state.with_untracked(|s| {
            s.as_ref()
                .map_or(r.project.clone(), |s| words::project_name(s, &r.project))
        });
        view! {
            <tr data-id=id.to_string()>
                <td class="num" data-label="Run">{id}</td>
                <td class="name" data-label="Project">{project}<span class="under dim">{if r.name.is_empty() { r.profile } else { format!("{} · {}", r.name, r.profile) }}</span>{words::left_out(s.unknown_tokens).map(|w| view! { <span class="under dim">{w}</span> })}</td>
                <td data-label="Result"><span class=format!("say {}", words::run(r.status).0)>{words::run(r.status).1}</span></td>
                <td data-label="Started">{fmt::stamp(started)}</td>
                <td class="num" data-label="Length">{move || fmt::span(ended.unwrap_or_else(|| app.now.get()) - started)}</td>
                <td class="num" data-label="Calls">{fmt::count(s.calls)}</td>
                <td class="num" data-label="Not ok">{if not_ok > 0 { view! { <span class="say bad">{fmt::count(not_ok)}</span> }.into_any() } else { "0".into_any() }}</td>
                <td class="num" data-label="Restarts">{s.restarts}</td>
                <td class="num" data-label="tok/s">{s.tps_p50.map(fmt::short)}</td>
                <td class="act"><a data-act="report" data-id=id.to_string() href=format!("/api/runs/{id}/report") target="_blank" rel="noopener">"Report"<span class="hidden">{format!(" of run {id}")}</span></a></td>
            </tr>
        }
    };
    view! {
        <section aria-labelledby="h-runs">
            <h2 id="h-runs">"Runs"</h2>
            <Fetching from=runs />
            {move || if list.with(Vec::is_empty) {
                runs.data.with(Option::is_some).then(|| view! { <p class="dim">"No runs yet. A run starts when a profile is set up."</p> }).into_any()
            } else {
                ().into_any()
            }}
            <table class="stack" hidden=move || list.with(Vec::is_empty)>
                <thead><tr><th class="num">"Run"</th><th>"Project"</th><th>"Result"</th><th>"Started"</th><th class="num">"Length"</th>
                    <th class="num">"Calls"</th><th class="num">"Not ok"</th><th class="num">"Restarts"</th>
                    <th class="num" title="Typical output speed">"tok/s"</th><th><span class="hidden">"Report"</span></th></tr></thead>
                <tbody><For each=move || list.get() key=|r| format!("{} {:?} {:?} {} {}", r.id, r.status, r.ended, r.summary.calls, r.summary.unknown_tokens) let:r>{row(r)}</For></tbody>
            </table>
        </section>
    }
}

#[component]
fn CompareRuns(runs: Fetched<Runs>) -> impl IntoView {
    let app = app();
    let (a, b) = (RwSignal::new(String::new()), RwSignal::new(String::new()));
    let options = Memo::new(move |_| {
        runs.data.with(|r| {
            let mut all: Vec<&Run> = r.iter().flat_map(|r| &r.runs).collect();
            all.sort_by_key(|r| std::cmp::Reverse(r.id));
            all.into_iter()
                .map(|r| (r.id.to_string(), run_words(r)))
                .collect::<Vec<_>>()
        })
    });
    // The older of the last two first, so that "change" reads forwards in time.
    Effect::new(move |_| {
        if a.with_untracked(String::is_empty) && b.with_untracked(String::is_empty) {
            options.with(|o| {
                if let [new, old, ..] = o.as_slice() {
                    a.set(old.0.clone());
                    b.set(new.0.clone());
                }
            });
        }
    });
    let asked = RwSignal::new(None::<String>);
    let turn = RwSignal::new(0_u64);
    let answer = fetched::<Compare>(move || asked.get(), move || turn.get());
    let too_few = Signal::derive(move || {
        if options.with(Vec::len) < 2 {
            Some("Two runs are needed.".to_owned())
        } else if a.with(|a| b.with(|b| a == b)) {
            Some("Choose two different runs.".to_owned())
        } else {
            None
        }
    });
    let value =
        |v: Option<f64>, unit: &str| v.map_or("none".to_owned(), |v| fmt::with_unit(v, unit));
    view! {
        <section aria-labelledby="h-compare">
            <h2 id="h-compare">"Compare two runs"</h2>
            <div class="row filters">
                <Choice label="First run" name="a" value=a options=options />
                <Choice label="Second run" name="b" value=b options=options />
                <Act act="compare" place="compare" label="Compare" blocked=too_few run=move |_| {
                    app.clear("compare");
                    asked.set(Some(format!("/api/runs/compare?a={}&b={}", fmt::url(&a.get_untracked()), fmt::url(&b.get_untracked()))));
                    turn.update(|t| *t += 1);
                } />
            </div>
            <Notes place="compare" />
            <Fetching from=answer />
            {move || answer.data.get().map(|c| view! {
                <div id="compare-result" class:loading=answer.loading.get()>
                    {c.notes.into_iter().map(|n| view! { <p>{n}</p> }).collect_view()}
                    <table class="stack">
                        <thead><tr><th>"Measure"</th><th class="num">{format!("Run {}", c.a.id)}</th><th class="num">{format!("Run {}", c.b.id)}</th>
                            <th class="num">"Change"</th><th>"Better"</th></tr></thead>
                        <tbody>{c.rows.into_iter().map(|r| view! {
                            <tr>
                                <td class="name">{r.label}</td>
                                <td class="num" data-label=format!("Run {}", c.a.id)>{value(r.a, &r.unit)}</td>
                                <td class="num" data-label=format!("Run {}", c.b.id)>{value(r.b, &r.unit)}</td>
                                <td class="num" data-label="Change">{r.change_pct.map_or("".into(), |p| format!("{}{}%", if p > 0.0 { "+" } else { "" }, fmt::short(p)))}</td>
                                <td data-label="Better">{match r.better.as_deref() {
                                    Some("a") => format!("run {}", c.a.id),
                                    Some("b") => format!("run {}", c.b.id),
                                    Some(other) => other.to_owned(),
                                    None => "no clear difference".into(),
                                }}</td>
                            </tr>
                        }).collect_view()}</tbody>
                    </table>
                </div>
            })}
        </section>
    }
}

#[component]
fn ReuseTable() -> impl IntoView {
    let reuse = fetched::<Reuse>(|| Some("/api/reuse?days=7".into()), || 0);
    view! {
        <section aria-labelledby="h-reuse">
            <h2 id="h-reuse">"Prompt text reused, last 7 days"</h2>
            <Fetching from=reuse />
            {move || reuse.data.get().map(|r| if r.models.is_empty() {
                view! { <p class="dim">"No calls in the last 7 days."</p> }.into_any()
            } else {
                view! {
                    <table class="stack">
                        <thead><tr><th>"Model"</th><th class="num">"Calls"</th><th class="num">"New tokens"</th><th class="num">"Reused tokens"</th>
                            <th class="num">"Reused"</th><th>"Advice"</th></tr></thead>
                        <tbody>{r.models.into_iter().map(|m| view! {
                            <tr>
                                <td class="name">{m.model}</td>
                                <td class="num" data-label="Calls">{fmt::count(m.calls)}</td>
                                <td class="num" data-label="New tokens">{fmt::count(m.prompt_tokens)}</td>
                                <td class="num" data-label="Reused tokens">{fmt::count(m.reused_tokens)}</td>
                                <td class="num" data-label="Reused">{m.reuse_pct.map(|p| fmt::with_unit(p, "%"))}</td>
                                <td data-label="Advice">{m.advice}</td>
                            </tr>
                        }).collect_view()}</tbody>
                    </table>
                }.into_any()
            })}
        </section>
    }
}
