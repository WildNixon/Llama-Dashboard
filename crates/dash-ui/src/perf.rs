//! How fast, how busy, what was asked: the last minutes from the live readings, the last month from the store.
use crate::{
    app::*,
    calls::Calls,
    chart::{Chart, Limit},
    fmt, live,
    parts::*,
    words,
};
use dash_types::*;
use leptos::prelude::*;
use serde::Deserialize;

/// Metric, title, what it means.
const CHARTS: [(&str, &str, &str); 10] = [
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

/// Seconds of a range that the live readings cover.
fn live_seconds(range: &str) -> Option<f64> {
    match range {
        "5min" => Some(300.0),
        "15min" => Some(900.0),
        _ => None,
    }
}

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
struct OneRun {
    run: Run,
}

#[component]
pub fn Performance() -> impl IntoView {
    let app = app();
    let f = app.forms;
    let range = f.range;
    let seconds = Memo::new(move |_| range.with(|r| live_seconds(r)));
    let two = Memo::new(move |_| (app.now.get() / 2.0) as u64);
    let now = fetched::<LiveHistory>(|| Some("/api/history".into()), move || two.get());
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
    let often = Memo::new(move |_| (app.now.get() / 300.0) as u64);
    let reuse = fetched::<Reuse>(|| Some("/api/reuse?days=7".into()), move || often.get());
    // Models with something to show: read just now, in memory, or called lately.
    let ids = Memo::new(move |_| {
        let mut all: Vec<String> = now
            .data
            .with(|n| n.iter().flat_map(|n| n.models.keys().cloned()).collect());
        let mut add = |id: &str| {
            if !id.is_empty() && !all.iter().any(|a| a == id) {
                all.push(id.to_owned());
            }
        };
        app.state.with(|s| {
            for s in s.iter() {
                s.models
                    .iter()
                    .filter(|m| m.status == "loaded")
                    .for_each(|m| add(&m.id));
                s.calls.iter().for_each(|c| add(&c.model));
            }
        });
        reuse
            .data
            .with(|r| r.iter().flat_map(|r| &r.models).for_each(|m| add(&m.model)));
        // The one chosen stays, whatever else comes and goes.
        f.perf_model.with(|c| c.iter().for_each(|c| add(c)));
        all
    });
    let first = app.pick(|s| {
        s.models
            .iter()
            .find(|m| m.status == "loaded")
            .map(|m| m.id.clone())
    });
    // Empty for all models. The first one loaded is shown until one is chosen.
    let model = Memo::new(move |_| {
        f.perf_model
            .get()
            .or_else(|| first.get())
            .or_else(|| ids.with(|i| i.first().cloned()))
            .unwrap_or_default()
    });
    let ranges = Memo::new(move |_| {
        let mut all: Vec<(String, String)> = [
            ("5min", "Last 5 minutes"),
            ("15min", "Last 15 minutes"),
            ("6", "Last 6 hours"),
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
        // A run is chosen before the list of runs is here again: it must not be dropped for that.
        let chosen = range.get();
        if chosen.starts_with("run:") && !all.iter().any(|o| o.0 == chosen) {
            all.push((chosen.clone(), format!("Run {}", &chosen[4..])));
        }
        all
    });
    let listed = Memo::new(move |_| {
        let chosen = range.with(|r| r.strip_prefix("run:").map(str::to_owned))?;
        runs.data.with(|r| {
            let mut all = r.iter().flat_map(|r| &r.runs);
            all.find(|r| r.id.to_string() == chosen).cloned()
        })
    });
    // The list ends with the last 50.
    let older = fetched::<OneRun>(
        move || {
            let id = range.with(|r| r.strip_prefix("run:").map(str::to_owned))?;
            let missing = runs.data.with(Option::is_some) && listed.with(Option::is_none);
            missing.then(|| format!("/api/runs/{id}"))
        },
        || 0,
    );
    // None until the times of the chosen run are known.
    let window = Memo::new(move |_| {
        let chosen = range.get();
        if let Some(id) = chosen.strip_prefix("run:") {
            let one = move || older.data.with(|r| r.as_ref().map(|r| r.run.clone()));
            let run = listed
                .get()
                .or_else(one)
                .filter(|r| r.id.to_string() == id)?;
            let to = run.ended.unwrap_or_else(|| (turn.get() * 30 + 30) as f64);
            return Some(format!("from={}&to={to}&run={id}", run.started));
        }
        let to = (turn.get() * 30 + 30) as f64;
        let long = live_seconds(&chosen).unwrap_or_else(|| chosen.parse().unwrap_or(6.0) * 3600.0);
        Some(format!("from={}&to={to}", to - long))
    });
    let card = app.pick(|s| {
        s.gpu
            .as_ref()
            .and_then(|g| g.first())
            .and_then(|g| g.total_mib)
    });
    let path = move |metric: &str| {
        let only = model.with(|m| {
            if m.is_empty() {
                String::new()
            } else {
                format!("&model={}", fmt::url(m))
            }
        });
        let window = window.get()?;
        Some(format!(
            "/api/history?metric={metric}&{window}{only}&points=300"
        ))
    };
    let charts = CHARTS.map(|(metric, title, about)| {
        let data = fetched::<History>(move || path(metric), || 0);
        let limit = Signal::derive(move || -> Limit {
            if metric == "vram" {
                card.get().map(|c| ("card holds", c))
            } else {
                None
            }
        });
        view! { <Chart title=title about=about metric=metric from=data limit=limit /> }
    });
    // The writing speed comes from the live readings or from the store, and is drawn the same way.
    let stored = fetched::<History>(
        move || seconds.with(Option::is_none).then(|| path("tps")).flatten(),
        || 0,
    );
    let speed = Fetched {
        data: RwSignal::new(None),
        error: RwSignal::new(None),
        loading: RwSignal::new(false),
    };
    Effect::new(move |_| match seconds.get() {
        Some(s) => {
            speed.data.set(
                now.data
                    .with(|n| n.as_ref().map(|n| live::as_history(n, &model.get(), s))),
            );
            speed.error.set(now.error.get());
            speed.loading.set(false);
        }
        None => {
            speed.data.set(stored.data.get());
            speed.error.set(stored.error.get());
            speed.loading.set(stored.loading.get());
        }
    });
    let says = Callback::new(move |(id, t): (String, f64)| {
        now.data.with(|n| {
            let m = n.as_ref()?.models.get(&id)?;
            live::silent(m, m.t.iter().position(|x| *x == t)?)
        })
    });
    let pick = move |id: String, words: String| {
        let mine = StoredValue::new(id);
        view! {
            <button type="button" class="tall any" data-perf=mine.get_value()
                aria-pressed=move || model.with(|m| mine.with_value(|x| x == m)).to_string()
                on:click=move |_| f.perf_model.set(Some(mine.get_value()))>{words}</button>
        }
    };
    let quick = move |value: &'static str, words: &'static str| {
        view! {
            <button type="button" class="tall" data-range=value aria-pressed=move || range.with(|r| r == value).to_string()
                on:click=move |_| range.set(value.to_owned())>{words}</button>
        }
    };
    view! {
        <div class="row">
            <h2 class="view-title">"Performance"</h2>
            <span class="grow"></span>
            <div class="row tight" role="group" aria-label="Model">
                <For each=move || ids.get() key=|id| id.clone() let:id>{pick(id.clone(), id)}</For>
                <Show when=move || ids.with(|i| i.len() > 1)>{pick(String::new(), "All models".to_owned())}</Show>
            </div>
            <div class="row tight" role="group" aria-label="Time range">
                {quick("5min", "5 min")}
                {quick("15min", "15 min")}
                <Choice label="Time" bare=true name="range" value=range options=ranges />
            </div>
        </div>
        {move || (ids.with(Vec::is_empty) && now.data.with(Option::is_some)).then(|| view! {
            <p class="card empty">"No model is loaded. Charts appear here once a model is loaded and answering requests."</p>
        })}
        <section class="card pile near" aria-label="Writing speed" hidden=move || ids.with(Vec::is_empty)>
            <Chart title="Writing speed" about="higher is better" metric="tps" from=speed limit=Signal::stored(None) ago=seconds says=says>
                <SpeedNow model=model />
            </Chart>
        </section>
        <Show when=move || seconds.with(Option::is_some) && !ids.with(Vec::is_empty)>
            <Lanes now=now model=model seconds=Signal::derive(move || seconds.get().unwrap_or(900.0)) />
        </Show>
        <Tiles model=model reuse=reuse />
        <Calls model=model />
        <section class="card pile" aria-labelledby="h-charts">
            <h3 id="h-charts">"More charts for this time"</h3>
            <Fetching from=older />
            <div class="charts">{charts}</div>
        </section>
        <RunList runs=runs />
        <CompareRuns runs=runs />
    }
}

/// The big figure over the chart: the speed at this moment, or why there is none.
#[component]
fn SpeedNow(model: Memo<String>) -> impl IntoView {
    let app = app();
    let aged = app.is_aged();
    let figure = Memo::new(move |_| {
        let only = model.get();
        let old = aged.get();
        app.state.with(|s| {
            let all = s.iter().flat_map(|s| &s.models);
            let on: Vec<&Stats> = all
                .filter(|m| m.status == "loaded" && (only.is_empty() || m.id == only))
                .filter(|m| m.activity != Some(Activity::NotAnswering))
                .filter_map(|m| m.stats.as_ref())
                .collect();
            let tps: f64 = on.iter().map(|s| s.tps_live).fold(0.0, |a, b| a + b);
            match on.iter().find(|s| s.busy > 0) {
                _ if old || on.is_empty() => Err("Not known now".to_owned()),
                _ if tps >= 0.005 => Ok(format!("{tps:.1}")),
                Some(s) => {
                    let w = words::output_now(s);
                    let first = w.chars().next().map(|c| c.to_uppercase().to_string());
                    Err(first.unwrap_or_default() + w.get(1..).unwrap_or(""))
                }
                None => Err("Idle now".into()),
            }
        })
    });
    move || {
        match figure.get() {
        Ok(n) => view! { <p id="speed-now" class="val"><span class="big mid">{n}</span><span class="dim">"tokens / s now"</span></p> }.into_any(),
        Err(w) => view! { <p id="speed-now" class="val"><span class="big mid words">{w}</span></p> }.into_any(),
    }
    }
}

/// When requests waited and what each slot did, on one line of time.
#[component]
fn Lanes(
    now: Fetched<LiveHistory>,
    model: Memo<String>,
    #[prop(into)] seconds: Signal<f64>,
) -> impl IntoView {
    let lanes = move || {
        let (only, long) = (model.get(), seconds.get());
        now.data.with(|n| {
            let Some(n) = n else { return ().into_any() };
            let start = n.now - long;
            let shown: Vec<_> = n.models.iter().filter(|(id, _)| only.is_empty() || **id == only).collect();
            let named = shown.len() > 1;
            let (mut waits, mut busy) = (Vec::new(), Vec::new());
            let lanes = shown.into_iter().map(|(id, m)| {
                let line = live::spells(&m.t, start, |i| m.queued.get(i).is_some_and(|q| *q > 0));
                waits.extend(line.iter().map(|w| w.to - w.from));
                busy.extend(live::busy(m, start));
                let slots = m.slots.iter().enumerate().map(|(k, codes)| {
                    let of = |code: u8| live::spells(&m.t, start, |i| codes.get(i) == Some(&code));
                    lane(format!("Slot {k}"), "", vec![(of(1), "f-read", "Reading the prompt"), (of(2), "f-write", "Writing")], start, long)
                }).collect_view();
                view! {
                    {named.then(|| view! { <p class="small strong any">{id.clone()}</p> })}
                    {lane("Waiting".into(), "requests in line", vec![(line, "f-wait", "Waiting")], start, long)}
                    {slots}
                }
            }).collect_view();
            let sum = if busy.is_empty() {
                "No activity recorded in this window yet.".to_owned()
            } else {
                let share = busy.iter().sum::<f64>() / busy.len() as f64;
                let longest = waits.iter().copied().fold(0.0, f64::max);
                format!(
                    "Slots were busy {} of the time and requests waited {}{}.",
                    fmt::percent(share),
                    fmt::plural(waits.len(), "time", "times"),
                    if waits.is_empty() { String::new() } else { format!(", the longest about {longest:.0} s") }
                )
            };
            view! {
                {lanes}
                <div class="xaxis lanes"><span>{format!("{} min ago", fmt::short(long / 60.0))}</span>
                    <span>{format!("{} min ago", fmt::short(long / 120.0))}</span><span>"now"</span></div>
                <p id="lanes-sum" class="small soft">{sum}</p>
            }.into_any()
        })
    };
    view! {
        <section id="lanes" class="card pile" aria-labelledby="h-lanes">
            <div class="row apart">
                <h3 id="h-lanes">"What each slot was doing"</h3>
                <div class="legend">
                    {swatch("f-wait", "Waiting for a slot")}
                    {swatch("f-read", "Reading the prompt")}
                    {swatch("f-write", "Writing")}
                </div>
            </div>
            {lanes}
        </section>
    }
}

type Mark = (Vec<live::Spell>, &'static str, &'static str);

fn lane(
    name: String,
    note: &'static str,
    marks: Vec<Mark>,
    start: f64,
    long: f64,
) -> impl IntoView {
    let label = marks
        .iter()
        .map(|(s, _, word)| {
            let secs: f64 = s.iter().map(|s| s.to - s.from).sum();
            format!(
                "{word} {}, {secs:.0} s in all",
                fmt::plural(s.len(), "time", "times")
            )
        })
        .collect::<Vec<_>>()
        .join("; ");
    let label = format!("{name}: {label}");
    let rects = marks.into_iter().flat_map(|(spells, look, word)| {
        spells.into_iter().map(move |s| {
            let x = 1000.0 * (s.from - start) / long;
            let w = (1000.0 * (s.to - s.from) / long).max(2.0); // 0.2% of the lane, so that a short spell can be seen
            view! { <rect class=look x=format!("{x:.1}") y="0" width=format!("{w:.1}") height="22"><title>{format!("{word}, {:.0} s", s.to - s.from)}</title></rect> }
        })
    }).collect_view();
    view! {
        <div class="lane" data-lane=name.clone()>
            <div class="who"><b>{name.clone()}</b>{(!note.is_empty()).then(|| view! { <span class="under">{note}</span> })}</div>
            <svg class="track" viewBox="0 0 1000 22" preserveAspectRatio="none" role="img" aria-label=label>{rects}</svg>
        </div>
    }
}

/// Four figures about the calls of one model, each with what to make of it.
#[component]
fn Tiles(model: Memo<String>, reuse: Fetched<Reuse>) -> impl IntoView {
    let app = app();
    let fresh = app.pick(|s| s.calls.clone());
    let newest = app.pick(|s| s.calls.last().map(|c| c.id));
    let turn = StoredValue::new(0_u64);
    let last = fetched::<crate::calls::Rows>(
        move || {
            Some(model.with(|m| {
                if m.is_empty() {
                    "/api/calls?n=300".to_owned()
                } else {
                    format!("/api/calls?n=300&model={}", fmt::url(m))
                }
            }))
        },
        move || {
            newest.get();
            turn.update_value(|n| *n += 1);
            turn.get_value()
        },
    );
    let calls = Memo::new(move |_| {
        let only = model.get();
        // The newest calls come with the state; the stored ones reach further back.
        let mut all = fresh.get();
        last.data.with(|r| {
            let new = |c: &&Call| all.iter().all(|a| a.id != c.id);
            let old: Vec<_> = r
                .iter()
                .flat_map(|r| &r.calls)
                .filter(new)
                .cloned()
                .collect();
            all.extend(old);
        });
        all.retain(|c| (only.is_empty() || c.model == only) && c.tokens_known);
        all
    });
    let stats = app.pick(move |s| {
        let only = model.get();
        let m = s.models.iter().find(|m| m.id == only)?;
        let st = m.stats.as_ref()?;
        Some((
            st.ctx_peak,
            st.slots.first().map(|s| s.n_ctx).or(m.ctx).unwrap_or(0),
            st.drafted,
            st.draft_accepted,
        ))
    });
    let advice = Memo::new(move |_| {
        reuse.data.with(|r| {
            r.iter()
                .flat_map(|r| &r.models)
                .find(|m| model.with(|x| *x == m.model))
                .and_then(|m| m.advice.clone())
        })
    });
    view! {
        <section id="tiles" class="kpis" aria-label="Efficiency">
            {move || calls.with(|c| reading_tile(c))}
            {move || calls.with(|c| reuse_tile(c, advice.get()))}
            <Show when=move || model.with(|m| !m.is_empty())>
                {move || context_tile(stats.get())}
                {move || draft_tile(stats.get())}
            </Show>
        </section>
    }
}

fn tile(
    id: &'static str,
    title: &'static str,
    big: String,
    unit: String,
    body: AnyView,
) -> AnyView {
    let class = if big == "Not set up" {
        "card pile near dash"
    } else {
        "card pile near"
    };
    let words = !big.starts_with(|c: char| c.is_ascii_digit() || c == '–');
    view! {
        <div class=class data-tile=id>
            <h3 class="small dim">{title}</h3>
            <p class="val"><span class="big mid" class:words=words>{big}</span><span class="dim">{unit}</span></p>
            {body}
        </div>
    }
    .into_any()
}

fn say(text: String) -> AnyView {
    view! { <p class="small soft">{text}</p> }.into_any()
}

fn reading_tile(calls: &[Call]) -> AnyView {
    const TITLE: &str = "Prompt reading time";
    let refused = |c: &&Call| c.status != CallStatus::Rejected;
    let mut reads: Vec<f64> = calls.iter().filter(refused).map(|c| c.prompt_s).collect();
    reads.sort_by(f64::total_cmp);
    let Some(mid) = words::median(&reads) else {
        return tile(
            "reading",
            TITLE,
            "–".into(),
            String::new(),
            say("No finished calls for this model yet.".into()),
        );
    };
    let top = reads[reads.len() - 1].ceil().max(1.0);
    let mut bins = [0_u32; 12];
    for r in &reads {
        bins[((12.0 * r / top) as usize).min(11)] += 1;
    }
    let most = f64::from(*bins.iter().max().unwrap_or(&1));
    let slow = reads[((0.95 * reads.len() as f64) as usize).min(reads.len() - 1)];
    let body = view! {
        <div class="hist" role="img" aria-label=format!("Spread of prompt reading times over {} calls", reads.len())>
            {bins.into_iter().enumerate().map(|(i, n)| {
                let at = |i: usize| i as f64 * top / 12.0;
                view! { <i title=format!("{:.1} to {:.1} s: {n} calls", at(i), at(i + 1)) style:height=format!("{:.0}%", 100.0 * f64::from(n) / most)></i> }
            }).collect_view()}
        </div>
        <div class="xaxis"><span>"0 s"</span><span>{format!("{} s", fmt::short(top / 2.0))}</span><span>{format!("{} s", fmt::short(top))}</span></div>
        <p class="small soft">{format!("19 in 20 calls were read within {}. Time spent waiting for a slot is not included.", fmt::secs(slow))}</p>
    };
    tile(
        "reading",
        TITLE,
        fmt::tenths(mid),
        "s typical".into(),
        body.into_any(),
    )
}

fn reuse_tile(calls: &[Call], advice: Option<String>) -> AnyView {
    const TITLE: &str = "Prompt reused from cache";
    let known: Vec<(u64, u64)> = calls
        .iter()
        .filter_map(|c| Some((c.cached_tokens?, c.prompt_tokens)))
        .collect();
    let (cached, fresh) = known.iter().fold((0, 0), |a, c| (a.0 + c.0, a.1 + c.1));
    if cached + fresh == 0 {
        return tile(
            "reuse",
            TITLE,
            "–".into(),
            String::new(),
            say("Shown once calls finish while the dashboard is watching.".into()),
        );
    }
    let pct = share(cached as f64, (cached + fresh) as f64);
    // Its figures are of a week, not of the calls above.
    let advice = advice.map_or("Reused text is not read again, so answers start sooner. A low share means prompts change near the start.".into(), |a| format!("Over 7 days: {a}"));
    let based = format!(
        "Of the last {}. ",
        fmt::plural(known.len(), "call", "calls")
    );
    let body = view! {
        {bar(vec![(pct, "f-cache"), (100.0 - pct, "f-read")], format!("{pct:.0}% of prompt tokens reused"))}
        <p class="small soft">{based}{advice}</p>
    };
    tile(
        "reuse",
        TITLE,
        format!("{pct:.0}%"),
        "of prompt tokens".into(),
        body.into_any(),
    )
}

type Counts = Option<(u64, u64, u64, u64)>;

fn context_tile(stats: Counts) -> AnyView {
    const TITLE: &str = "Most context used";
    let Some((peak, ctx, _, _)) = stats.filter(|s| s.0 > 0 && s.1 > 0) else {
        return tile(
            "context",
            TITLE,
            "–".into(),
            String::new(),
            say("Shown once the model has answered a request.".into()),
        );
    };
    let pct = share(peak as f64, ctx as f64).min(100.0);
    let advice = match pct {
        p if p < 40.0 => format!(
            "No request used more than {}% of the window. A smaller context would free memory.",
            p.ceil()
        ),
        p if p > 90.0 => {
            "Requests come close to filling the window. Consider a larger context.".to_owned()
        }
        p => format!(
            "The largest request filled {p:.0}% of the window. The context is sized about right."
        ),
    };
    let body = view! {
        {bar(vec![(pct, "f-soft")], format!("{pct:.0}% of the context window at most"))}
        <p class="small soft">{advice}</p>
    };
    tile(
        "context",
        TITLE,
        fmt::count(peak),
        format!("of {} tokens", fmt::count(ctx)),
        body.into_any(),
    )
}

fn draft_tile(stats: Counts) -> AnyView {
    const TITLE: &str = "Draft model speed-up";
    let Some((_, _, drafted, kept)) = stats.filter(|s| s.2 > 0) else {
        return tile("draft", TITLE, "No guesses yet".into(), String::new(), say(
            "A small draft model can guess tokens ahead and the main model checks them. If it has none, add model-draft to this model in models.ini, then this card shows how many guesses were accepted.".into(),
        ));
    };
    let pct = share(kept as f64, drafted as f64);
    let body = view! {
        {bar(vec![(pct, "f-soft")], format!("{pct:.0}% of drafted tokens accepted"))}
        <p class="small soft">{format!("{} of {} drafted tokens were kept by the main model. Higher means more speed-up.", fmt::count(kept), fmt::count(drafted))}</p>
    };
    tile(
        "draft",
        TITLE,
        format!("{pct:.0}%"),
        "of guesses accepted".into(),
        body.into_any(),
    )
}

/// Whatever a row shows, so that each change is drawn.
fn key(r: &Run) -> String {
    let s = &r.summary;
    format!(
        "{} {:?} {:?} {} {} {} {} {:?} {}",
        r.id, r.status, r.ended, s.calls, s.ok, s.unknown_tokens, s.restarts, s.tps_p50, r.name
    )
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
                <td class="r" data-label="Run">{id}</td>
                <th scope="row">{project}<span class="under">{if r.name.is_empty() { r.profile } else { format!("{} · {}", r.name, r.profile) }}</span>{words::left_out(s.unknown_tokens).map(|w| view! { <span class="under">{w}</span> })}</th>
                <td data-label="Result">{status(words::run(r.status))}</td>
                <td data-label="Started">{fmt::stamp(started)}</td>
                <td class="r" data-label="Length">{move || fmt::span(ended.unwrap_or_else(|| app.now.get()) - started)}</td>
                <td class="r" data-label="Calls">{fmt::count(s.calls)}</td>
                <td class="r" data-label="Not ok">{if not_ok > 0 { view! { <span class="say bad">{fmt::count(not_ok)}</span> }.into_any() } else { "0".into_any() }}</td>
                <td class="r" data-label="Restarts">{s.restarts}</td>
                <td class="r" data-label="tok/s">{s.tps_p50.map(fmt::short)}</td>
                <td class="act"><a data-act="report" data-id=id.to_string() href=format!("/api/runs/{id}/report") target="_blank" rel="noopener">"Report"<span class="hidden">{format!(" of run {id}")}</span></a></td>
            </tr>
        }
    };
    view! {
        <section class="card pile near" aria-labelledby="h-runs">
            <h3 id="h-runs">"Runs"</h3>
            <Fetching from=runs />
            {move || if list.with(Vec::is_empty) {
                runs.data.with(Option::is_some).then(|| view! { <p class="empty">"No runs yet. A run starts when a profile is set up."</p> }).into_any()
            } else {
                ().into_any()
            }}
            <div class="tbl" hidden=move || list.with(Vec::is_empty)><table class="fold">
                <thead><tr><th class="r">"Run"</th><th>"Project"</th><th>"Result"</th><th>"Started"</th><th class="r">"Length"</th>
                    <th class="r">"Calls"</th><th class="r">"Not ok"</th><th class="r">"Restarts"</th>
                    <th class="r" title="Typical output speed">"tok/s"</th><th><span class="hidden">"Report"</span></th></tr></thead>
                <tbody><For each=move || list.get() key=|r| key(r) let:r>{row(r)}</For></tbody>
            </table></div>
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
        <section class="card pile" aria-labelledby="h-compare">
            <h3 id="h-compare">"Compare two runs"</h3>
            <div class="row low">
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
                <div id="compare-result" class="pile near" class:loading=answer.loading.get()>
                    {c.notes.into_iter().map(|n| view! { <p class="small soft">{n}</p> }).collect_view()}
                    <div class="tbl"><table class="fold">
                        <thead><tr><th>"Measure"</th><th class="r">{format!("Run {}", c.a.id)}</th><th class="r">{format!("Run {}", c.b.id)}</th>
                            <th class="r">"Change"</th><th>"Better"</th></tr></thead>
                        <tbody>{c.rows.into_iter().map(|r| view! {
                            <tr>
                                <th scope="row">{r.label}</th>
                                <td class="r" data-label=format!("Run {}", c.a.id)>{value(r.a, &r.unit)}</td>
                                <td class="r" data-label=format!("Run {}", c.b.id)>{value(r.b, &r.unit)}</td>
                                <td class="r" data-label="Change">{r.change_pct.map_or("".into(), |p| format!("{}{}%", if p > 0.0 { "+" } else { "" }, fmt::short(p)))}</td>
                                <td data-label="Better">{match r.better.as_deref() {
                                    Some("a") => format!("run {}", c.a.id),
                                    Some("b") => format!("run {}", c.b.id),
                                    Some(other) => other.to_owned(),
                                    None => "no clear difference".into(),
                                }}</td>
                            </tr>
                        }).collect_view()}</tbody>
                    </table></div>
                </div>
            })}
        </section>
    }
}
