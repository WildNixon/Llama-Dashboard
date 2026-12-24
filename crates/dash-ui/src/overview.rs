//! The first view: the four figures, what runs now, the last calls; beside them the profile, the queue and other servers.
use crate::{app::*, calls::CallTable, fmt, parts::*, profile::Profiles, queue::Queue, words};
use dash_types::*;
use leptos::prelude::*;
use serde_json::json;

#[component]
pub fn Overview() -> impl IntoView {
    view! {
        <Findings />
        <Figures />
        <div class="cols">
            <div class="main pile">
                <Running />
                <RecentCalls />
            </div>
            <div class="side pile wide">
                <Profiles />
                <Queue />
                <WatchedServers />
            </div>
        </div>
    }
}

/// What the dashboard found out by itself, worst first, and what it has to say about its own readings.
#[component]
fn Findings() -> impl IntoView {
    let app = app();
    let findings = app.pick(|s| {
        let mut f = s.findings.clone();
        f.sort_by_key(|f| std::cmp::Reverse(f.severity));
        f
    });
    let notices = app.pick(|s| {
        let mut n = s.notices.clone();
        if s.ready && !s.calls_exact {
            n.push("Calls are being worked out from counters, not read from the server log. Some may be missing or joined together.".to_owned());
        }
        n
    });
    let none = Memo::new(move |_| findings.with(Vec::is_empty) && notices.with(Vec::is_empty));
    view! {
        <section class="card" aria-labelledby="h-findings" hidden=move || none.get()>
            <h2 id="h-findings">"Worth knowing"</h2>
            <ul class="findings small">
                {move || findings.get().into_iter().map(finding).collect_view()}
                {move || notices.get().into_iter().map(|n| view! {
                    <li><span class="dot off" aria-hidden="true"></span><span>{n}</span></li>
                }).collect_view()}
            </ul>
        </section>
    }
}

fn finding(f: Finding) -> impl IntoView {
    let (look, word) = words::severity(f.severity);
    let about = [f.model, f.project]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(", ");
    let dot = match look {
        "read" => "moving",
        "quiet" => "off",
        l => l,
    };
    view! {
        <li data-finding=f.id>
            <span class=format!("dot {dot}") aria-hidden="true"></span>
            <div>
                <b>{word}": "{f.title}</b>
                {(!about.is_empty()).then(|| view! { <span class="dim">" ("{about}")"</span> })}
                <p class="soft">{f.evidence}{(!f.suggestion.is_empty()).then(|| view! { " "<b>"Try: "</b>{f.suggestion} })}</p>
            </div>
        </li>
    }
}

/// One headline figure. `words` marks a figure that is not a number.
#[derive(Clone, PartialEq)]
struct Figure {
    id: &'static str,
    title: &'static str,
    big: String,
    words: bool,
    unit: String,
    bar: Option<(f64, String)>,
    under: String,
}

fn figure(f: Figure) -> impl IntoView {
    view! {
        <div class="card" data-kpi=f.id>
            <h3 class="small dim">{f.title}</h3>
            <p class="val"><span class="big" class:words=f.words>{f.big}</span><span class="dim">{f.unit}</span></p>
            {f.bar.map(|(pct, label)| view! {
                <div class="kpi-bar">{bar(vec![(pct, if pct > 90.0 { "f-bad" } else { "f-soft" })], label)}</div>
            })}
            <p class="small dim">{f.under}</p>
        </div>
    }
}

/// Models that answered the last reading.
fn answering(s: &State) -> Vec<&Stats> {
    let on = s
        .models
        .iter()
        .filter(|m| m.status == "loaded" && m.activity != Some(Activity::NotAnswering));
    on.filter_map(|m| m.stats.as_ref()).collect()
}

/// A model is loaded and does not answer.
fn is_silent(s: &State) -> bool {
    let mut all = s.models.iter();
    all.any(|m| m.activity == Some(Activity::NotAnswering))
}

fn generating(s: &State, old: bool) -> Figure {
    let live = answering(s);
    let doing = |p: SlotPhase| {
        live.iter()
            .flat_map(|s| &s.slots)
            .filter(|s| s.phase == p)
            .count()
    };
    let (writing, reading) = (doing(SlotPhase::Writing), doing(SlotPhase::Reading));
    let busy: u32 = live.iter().map(|s| s.busy).sum();
    let tps: f64 = live.iter().map(|s| s.tps_live).fold(0.0, |a, b| a + b); // the sum of nothing would be -0.0
    let silent = is_silent(s);
    let under = if live.is_empty() {
        if silent {
            "The model does not answer"
        } else {
            "No model is loaded"
        }
        .to_owned()
    } else if writing + reading + busy as usize == 0 {
        "All slots idle".into()
    } else if writing + reading == 0 {
        // Some servers count their busy slots without saying what each does.
        format!("{} at work", fmt::plural(busy as usize, "slot", "slots"))
    } else {
        format!(
            "{} writing, {reading} reading a prompt",
            fmt::plural(writing, "slot", "slots")
        )
    };
    let (big, words) = if old || (live.is_empty() && silent) {
        ("Not known".to_owned(), true)
    } else if tps < 0.005 && writing + reading + busy as usize > 0 {
        // A model at work never shows a speed of 0.
        let w = if writing == 0 && reading > 0 {
            "Reading a prompt"
        } else {
            "No output yet"
        };
        (w.to_owned(), true)
    } else {
        (format!("{tps:.1}"), false)
    };
    Figure {
        id: "speed",
        title: "Generating now",
        big,
        words,
        unit: if words {
            String::new()
        } else {
            "tokens / s".into()
        },
        bar: None,
        under,
    }
}

fn reading_time(s: &State) -> Figure {
    let known = s
        .calls
        .iter()
        .filter(|c| c.tokens_known && c.status != CallStatus::Rejected);
    let reads: Vec<f64> = known.map(|c| c.prompt_s).collect();
    let longest = reads.iter().copied().fold(0.0, f64::max);
    let mid = words::median(&reads);
    Figure {
        id: "reading",
        title: "Prompt reading time",
        big: mid.map_or("–".into(), fmt::tenths),
        words: false,
        unit: mid.map_or(String::new(), |_| "s typical".into()),
        bar: None,
        under: if reads.is_empty() {
            "No finished calls yet".into()
        } else {
            format!(
                "Longest {} in the last {}",
                fmt::secs(longest),
                fmt::plural(reads.len(), "call", "calls")
            )
        },
    }
}

fn waiting(s: &State, old: bool) -> Figure {
    let live = answering(s);
    let silent = live.is_empty() && is_silent(s);
    let n: u32 = live.iter().map(|s| s.deferred).sum();
    let longest = live.iter().filter_map(|s| s.waits.now).fold(0.0, f64::max);
    Figure {
        id: "waiting",
        title: "Waiting for a slot",
        big: if old || silent {
            "Not known".into()
        } else {
            n.to_string()
        },
        words: old || silent,
        unit: match n {
            _ if old || silent => "",
            1 => "request",
            _ => "requests",
        }
        .into(),
        bar: None,
        under: match n {
            _ if old => String::new(),
            _ if silent => "The model does not answer".into(),
            0 => "Nothing is waiting".into(),
            _ if longest > 0.0 => format!("Waiting about {} so far", fmt::secs(longest)),
            _ => "In line now".into(),
        },
    }
}

fn memory(s: &State) -> Figure {
    let card = s
        .gpu
        .iter()
        .flatten()
        .find_map(|g| g.used_mib.zip(g.total_mib));
    let empty = Figure {
        id: "memory",
        title: "Graphics memory",
        big: "–".into(),
        words: false,
        unit: String::new(),
        bar: None,
        under: "GPU stats unavailable".into(),
    };
    let Some((used, total)) = card.filter(|c| c.1 > 0.0) else {
        return empty;
    };
    let pct = share(used, total);
    Figure {
        big: format!("{:.1}", used / 1024.0),
        unit: format!("of {}", fmt::gb(total)),
        bar: Some((pct, format!("{pct:.0}% of graphics memory in use"))),
        under: format!("{} free", fmt::gb((total - used).max(0.0))),
        ..empty
    }
}

#[component]
fn Figures() -> impl IntoView {
    let app = app();
    let aged = app.is_aged();
    // The state changes each second; a figure is drawn again only when it changes itself.
    let make = move |build: fn(&State, bool) -> Figure| {
        let now = Memo::new(move |_| app.state.with(|s| s.as_ref().map(|s| build(s, aged.get()))));
        move || now.get().map(figure)
    };
    view! {
        <section class="kpis" aria-label=move || if aged.get() { "At that time" } else { "Right now" }>
            {make(generating)}
            {make(|s, _| reading_time(s))}
            {make(waiting)}
            {make(|s, _| memory(s))}
        </section>
    }
}

#[component]
fn Running() -> impl IntoView {
    let app = app();
    let ids = app.pick(|s| {
        let live = s
            .models
            .iter()
            .filter(|m| matches!(m.status.as_str(), "loaded" | "loading" | "unloading"));
        live.map(|m| m.id.clone()).collect::<Vec<_>>()
    });
    let up = app.pick(|s| s.server.phase == Phase::Running);
    let aged = app.is_aged();
    view! {
        <section class="pile" aria-labelledby="h-running">
            <div class="row apart">
                <h2 id="h-running">{move || if aged.get() { "Running at that time" } else { "Running now" }}</h2>
                <div class="legend">
                    {swatch("f-cache", "Reused from cache")}
                    {swatch("f-read", "New prompt")}
                    {swatch("f-write", "Written so far")}
                    {swatch("f-free", "Free")}
                </div>
            </div>
            {move || ids.with(Vec::is_empty).then(|| view! {
                <p class="card empty">{if up.get() { "No model is loaded. Open Models and press Load, or set up a profile." } else { "The server is not running." }}</p>
            })}
            <For each=move || ids.get() key=|id| id.clone() let:id>
                <Live id=id />
            </For>
        </section>
    }
}

/// One model in memory: its speed, its memory and its slots.
#[component]
fn Live(id: String) -> impl IntoView {
    let app = app();
    let aged = app.is_aged();
    let m = app.model(&id);
    let find = id.clone();
    let role = app.pick(move |s| {
        let check = s.profile.check.as_ref()?;
        let of = |name: &Option<String>, project: &Option<String>| {
            words::meant(s, name.as_deref(), project.as_deref())
        };
        let checked = of(&check.profile, &check.project);
        let same = checked.is_some() && checked == words::active(s);
        let found = check.models.iter().find(|m| same && m.id == find)?;
        Some(found.role.clone()).filter(|r| !r.is_empty())
    });
    let silent = Memo::new(move |_| m.with(|m| m.activity == Some(Activity::NotAnswering)));
    let old = Memo::new(move |_| silent.get() || aged.get());
    let busy = Memo::new(move |_| m.with(|m| m.stats.as_ref().is_some_and(|s| s.busy > 0)));
    let slots = Memo::new(move |_| {
        m.with(|m| {
            let st = m
                .stats
                .as_ref()
                .filter(|s| s.slots_ok && m.status == "loaded");
            st.filter(|_| !old.get())
                .map_or(vec![], |s| s.slots.iter().map(|s| s.id).collect::<Vec<_>>())
        })
    });
    let place = format!("m:{id}");
    let (open, press, about) = (id.clone(), (place.clone(), id.clone()), id.clone());
    view! {
        <article class="card pile live" data-id=id.clone() data-busy=move || if busy.get() { "1" } else { "0" }>
            <div class="row">
                <h3 class="any">{id.clone()}</h3>
                {move || role.get().map(|r| view! { <span class="tag">{r}</span> })}
                <span class="mono dim">
                    {move || m.with(|m| m.ctx.map(|c| format!("{} context · {}", fmt::count(c), slot_words(m.slots_conf))))}
                </span>
                {move || silent.get().then(|| view! { <Status badge=("bad", "Not answering".to_owned()) /> })}
                <span class="grow"></span>
                <div class="row tight">
                    <button type="button" class="sm" data-act="settings-open" data-id=id.clone() aria-label=format!("Settings for {id}")
                        on:click=move |_| app.settings(&open)>"Settings"</button>
                    <Act act="unload" id=Some(id.clone()) place=place.clone() class="sm danger" label="Unload" about=Some(about)
                        blocked=Signal::derive(move || m.with(|m| (m.status == "unloading").then(|| "The model is still unloading.".to_owned())))
                        run=move |_| app.press(&press.0, "/api/models/unload", json!({"model": press.1}), crate::top::answer_note) />
                </div>
            </div>
            <Notes place=place />
            {move || m.with(|m| match (m.status.as_str(), &m.stats) {
                ("loading", _) => {
                    let done = m.load_progress.map_or("Loading into memory…".to_owned(), |p| format!("Loading into memory, {} done", fmt::percent(p)));
                    view! { <p class="empty">{done}</p> }.into_any()
                }
                ("unloading", _) => view! { <p class="empty">"Unloading…"</p> }.into_any(),
                (_, None) => view! { <p class="empty">"No activity data."</p> }.into_any(),
                (_, Some(st)) => view! {
                    {pairs(m, st, old.get())}
                    {if old.get() {
                        Some("Slot details are left out until the model answers again.")
                    } else {
                        (!st.slots_ok).then_some("Slot details are not available from this server.")
                    }.map(|t| view! { <p class="empty">{t}</p> })}
                }.into_any(),
            })}
            <For each=move || slots.get() key=|id| *id let:n><SlotRow model=m number=n /></For>
        </article>
    }
}

fn slot_words(n: Option<u32>) -> String {
    n.map_or("shared slots".into(), |n| {
        fmt::plural(n as usize, "slot", "slots")
    })
}

fn pairs(m: &Model, s: &Stats, old: bool) -> impl IntoView + use<> {
    let now = match (old, s.busy) {
        (true, _) => words::NOT_KNOWN.to_owned(),
        (_, 0) => "idle".into(),
        _ => words::output_now(s),
    };
    let last = words::some_speed(s.tps_avg).unwrap_or("none yet".into());
    let waits = match s.deferred {
        0 => "none".to_owned(),
        n => fmt::plural(n as usize, "request", "requests"),
    };
    let pair =
        |name: &'static str, value: String| view! { <div><dt>{name}</dt><dd>{value}</dd></div> };
    let spill = m.vram_shared_mib.map(|v| {
        // A little is always there: the driver keeps its own books in system memory.
        let look = if v > 300.0 { "bad" } else { "" };
        view! { <div><dt>"Spilled to system memory"</dt><dd class=look>{fmt::mem(v)}</dd></div> }
    });
    let limit = m.speed.as_ref().filter(|s| s.last_tps > 0.0).map(|s| {
        let title = format!(
            "The last call wrote {} of the {} tokens a second that this card's memory speed allows at most",
            fmt::short(s.last_tps), fmt::short(s.limit_tps)
        );
        view! { <div title=title><dt>"Of the card's speed limit"</dt><dd>{format!("{:.0}%", s.percent)}</dd></div> }
    });
    view! {
        <dl class="pairs">
            {pair("Speed now", now)}
            {pair("Last call", last)}
            {(!old).then(|| pair("Waiting", waits))}
            {m.vram_dedicated_mib.map(|v| pair("On the card", fmt::mem(v)))}
            {spill}
            {limit}
            <div><dt>"Since load"</dt><dd class="light">{format!("{} tokens read · {} written", fmt::count(s.tokens_in), fmt::count(s.tokens_out))}</dd></div>
            {old.then(|| pair("Last reading", fmt::clock(s.read_at, true)))}
        </dl>
    }
}

#[component]
fn SlotRow(model: Memo<Model>, number: i64) -> impl IntoView {
    let s = Memo::new(move |_| {
        model.with(|m| {
            m.stats
                .as_ref()
                .and_then(|s| s.slots.iter().find(|s| s.id == number).cloned())
                .unwrap_or_default()
        })
    });
    let doing = Memo::new(move |_| {
        s.with(|s| {
            let a = if s.busy && s.activity == Activity::Idle {
                Activity::Generating
            } else {
                s.activity
            };
            words::doing(a, s.prompt_progress)
        })
    });
    let parts = Memo::new(move |_| s.with(words::parts));
    let bar = move || {
        let whole = s.with(|s| s.n_ctx) as f64;
        let [cached, fresh, written, free] = parts.get();
        let label = format!(
            "Context: {} reused from cache, {} new prompt, {} written, {} free",
            fmt::count(cached),
            fmt::count(fresh),
            fmt::count(written),
            fmt::count(free)
        );
        bar(
            [
                (cached, "f-cache"),
                (fresh, "f-read"),
                (written, "f-write"),
                (free, "f-free"),
            ]
            .into_iter()
            .filter(|p| p.0 > 0)
            .map(|(n, look)| (share(n as f64, whole), look))
            .collect(),
            label,
        )
    };
    let speed = move || {
        s.with(|s| {
            let writes = s.busy && s.activity != Activity::Reading;
            writes.then(|| words::slot_output(s))
        })
    };
    let work = move || {
        s.with(|s| {
            let read = (s.activity == Activity::Reading && s.prompt_total > 0).then(|| {
                format!(
                    "{} of {} prompt tokens read",
                    fmt::count(s.prompt_done),
                    fmt::count(s.prompt_total)
                )
            });
            let left = s
                .remaining
                .filter(|r| s.busy && *r >= 0)
                .map(|r| format!("at most {} more to write", fmt::count(r as u64)));
            let set = s
                .params
                .as_ref()
                .map(|p| words::params(p, s.task))
                .filter(|t| !t.is_empty());
            [read, left, set]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · ")
        })
    };
    let fact = move |name: &'static str, part: &'static str, i: usize| {
        view! {
            <div><dt>{name}</dt><dd class="num" data-part=part>{move || format!("{} tokens", fmt::count(parts.with(|p| p[i])))}</dd></div>
        }
    };
    view! {
        <details class="slot" data-slot=number.to_string()>
            <summary>
                <span class="mono dim">"slot "{number}</span>
                <Status badge=Signal::derive(move || doing.get()) />
                {bar}
                <span class="mono soft used">{move || s.with(|s| format!("{} / {}", fmt::count(s.ctx_used), fmt::count(s.n_ctx)))}</span>
                <span class="mono speed">{speed}</span>
            </summary>
            <div class="more">
                <dl class="facts">
                    {fact("Reused from cache", "cached", 0)}
                    {fact("New prompt", "new", 1)}
                    {fact("Written so far", "written", 2)}
                    {fact("Room left", "free", 3)}
                </dl>
                <p class="mono soft">{work}</p>
            </div>
        </details>
    }
}

/// Servers that the dashboard only looks at, a card for each group of the configuration.
#[component]
fn WatchedServers() -> impl IntoView {
    let groups = app().pick(|s| {
        let mut all: Vec<String> = Vec::new();
        for w in &s.watched {
            if !all.contains(&w.group) {
                all.push(w.group.clone());
            }
        }
        all
    });
    view! { <For each=move || groups.get() key=|g| g.clone() let:group><WatchedGroup group=group /></For> }
}

#[component]
fn WatchedGroup(group: String) -> impl IntoView {
    let app = app();
    let title = match group.chars().next() {
        None => "Watched servers".to_owned(),
        Some(c) => format!("{}{} servers", c.to_uppercase(), &group[c.len_utf8()..]),
    };
    let watched = app.pick(move |s| {
        let mine = s.watched.iter().filter(|w| w.group == group);
        mine.map(|w| (w.port, w.up)).collect::<Vec<_>>()
    });
    let ports = Memo::new(move |_| watched.with(|w| w.iter().map(|w| w.0).collect::<Vec<_>>()));
    let sum = move || {
        watched.with(|w| match w.iter().filter(|w| w.1).count() {
            0 => format!("All {} off", w.len()),
            up => format!("{up} of {} on", w.len()),
        })
    };
    view! {
        <section class="card pile near" aria-label=title.clone()>
            <div class="row apart"><h2 class="any">{title.clone()}</h2><span class="small dim">{sum}</span></div>
            <ul class="list small">
                <For each=move || ports.get() key=|p| *p let:port><WatchedRow port=port /></For>
            </ul>
        </section>
    }
}

#[component]
fn WatchedRow(port: u16) -> impl IntoView {
    let app = app();
    let w = app.pick(move |s| {
        s.watched
            .iter()
            .find(|w| w.port == port)
            .cloned()
            .unwrap_or_default()
    });
    let slot = format!("port:{port}");
    let press_slot = slot.clone();
    let activity = move |w: &Watched| {
        let st = w.stats.as_ref().filter(|_| w.up && w.llama)?;
        Some(if !st.slots_ok {
            "It does not tell what it is doing. It may be reading a long prompt.".to_owned()
        } else if st.busy > 0 {
            format!(
                "{}/{} slots busy · {}",
                st.busy,
                st.slots.len(),
                words::output_now(st)
            )
        } else {
            let last = words::some_speed(st.tps_avg)
                .map_or(String::new(), |t| format!(" · last call {t}"));
            format!(
                "{} idle{last}",
                fmt::plural(st.slots.len(), "slot", "slots")
            )
        })
    };
    let detail = move || {
        w.with(|w| {
            let note = Some(w.note.clone()).filter(|n| !n.is_empty());
            [w.model.clone(), activity(w).or(note)]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · ")
        })
    };
    // There is a button only where there is something to stop.
    let ours = Memo::new(move |_| w.with(|w| w.up && w.llama));
    view! {
        <li data-id=port.to_string() data-up=move || w.with(|w| if w.up { "1" } else { "0" })>
            <span class="mono dim port">{port.to_string()}</span>
            <span class="body"><b>{move || w.with(|w| w.name.clone())}</b><span class="tiny dim">{detail}</span></span>
            <Status badge=Signal::derive(move || w.with(words::watched)) />
            {
                let slot = slot.clone();
                move || ours.get().then(|| {
                    let press_slot = press_slot.clone();
                    view! {
                        <Act act="watched-stop" id=Some(port.to_string()) place=slot.clone() class="sm danger" label="Stop"
                            about=Some(format!("the server on port {port}"))
                            run=move |_| app.press(&press_slot, "/api/watched/stop", json!({"port": port}), answer) />
                    }
                })
            }
            <Notes place=slot />
        </li>
    }
}

fn answer(v: &serde_json::Value) -> Option<String> {
    let already = v.get("already").and_then(|a| a.as_bool()) == Some(true);
    already.then(|| "It had already stopped.".to_owned())
}

#[component]
fn RecentCalls() -> impl IntoView {
    let calls = app().pick(|s| s.calls.iter().rev().take(6).cloned().collect::<Vec<_>>());
    view! {
        <section class="card pile near" aria-labelledby="h-calls">
            <div class="row apart">
                <h2 id="h-calls">"Recent calls"</h2>
                <a class="button sm" href="#performance">"Charts and history"</a>
            </div>
            <CallTable calls=calls />
            {move || calls.with(Vec::is_empty).then(|| view! { <p class="empty">"No finished calls yet."</p> })}
        </section>
    }
}
