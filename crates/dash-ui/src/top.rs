//! What stays on the page in every view: is it working, does anything wait for the user, where to go.
use crate::{app::*, fmt, parts::*, words};
use dash_types::*;
use leptos::prelude::*;
use serde_json::json;
use std::collections::HashMap;
use wasm_bindgen::JsCast;

#[component]
pub fn Top() -> impl IntoView {
    let app = app();
    let aged = app.is_aged();
    let seen = Memo::new(move |_| app.state.with(Option::is_some));
    let down = Memo::new(move |_| matches!(app.link.get(), Link::Down(_)));
    let phase = app.pick(|s| s.server.phase);
    let pill = Memo::new(move |_| match (down.get(), seen.get()) {
        (true, _) => ("bad", "Launcher offline".to_owned()),
        (_, false) => ("off", "Connecting".to_owned()),
        // The pill names the server now, so an old reading has no colour of its own.
        _ if aged.get() => ("off", words::past(&words::phase(phase.get()).1)),
        _ => words::phase(phase.get()),
    });
    let info = app.pick(server_info);
    let more = app.pick(|s| {
        let pid = s.server.pid.map(|p| format!("process {p}"));
        let build = s.server.build.as_ref().map(|b| format!("llama.cpp {b}"));
        [pid, build]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(", ")
    });
    let gpus = app.pick(|s| s.gpu.clone().unwrap_or_default());
    view! {
        <div class="head">
            <header>
                <div class="wrap">
                    <div class="top">
                        <div class="brand">
                            <svg aria-hidden="true" width="26" height="26" viewBox="0 0 26 26">
                                <rect width="26" height="26" rx="7" fill="currentColor" />
                                <path d="M8 19V9.5C8 8 9 7 10.2 7s2.2 1 2.2 2.5V13h3.4c1.3 0 2.2 1 2.2 2.2V19" fill="none" stroke-width="2" stroke-linecap="round" />
                            </svg>
                            <h1>"Llama dashboard"</h1>
                        </div>
                        <span id="server-pill" class=move || format!("pill {}", pill.get().0) data-phase=move || phase_word(down.get(), phase.get())>
                            <span class=move || format!("dot {}", pill.get().0) aria-hidden="true"></span>
                            <span>{move || pill.get().1}</span>
                        </span>
                        <span id="server-info" class="mono dim" title=move || more.get()>{move || info.get()}</span>
                        <span class="grow"></span>
                        <span id="gpu" class="small dim">
                            {move || gpus.get().into_iter().map(card).collect_view()}
                        </span>
                        <StartOrStop />
                    </div>
                    <nav aria-label="Sections">
                        {Screen::ALL
                            .map(|(v, id, name)| {
                                view! {
                                    <a href=format!("#{id}") data-tab=id aria-current=move || (app.view.get() == v).then_some("page")>
                                        {name}
                                    </a>
                                }
                            })}
                    </nav>
                </div>
            </header>
            <div class="alerts">
                <div class="wrap">
                    <AllowStrip />
                    <Banner />
                    <Notes place="start" />
                    <Notes place="stop" />
                    // Laid over the view, so that it moves nothing.
                    {move || app.missed.get().then(|| view! {
                        <p class="told" role="status">
                            <button type="button" class="sm" data-act="notice-show" on:click=move |_| show_notice()>"1 new notice"</button>
                        </p>
                    })}
                </div>
            </div>
        </div>
    }
}

fn show_notice() {
    window().scroll_to_with_x_and_y(0.0, 0.0);
    let button = document().query_selector("#advice button").ok().flatten();
    if let Some(b) = button.and_then(|b| b.dyn_into::<web_sys::HtmlElement>().ok()) {
        let _ = b.focus();
    }
}

fn phase_word(down: bool, p: Phase) -> &'static str {
    match p {
        _ if down => "offline",
        Phase::Stopped => "stopped",
        Phase::Starting => "starting",
        Phase::Running => "running",
        Phase::Stopping => "stopping",
        Phase::Crashed => "crashed",
    }
}

fn card(g: Gpu) -> impl IntoView {
    let name = g.name.replace("NVIDIA GeForce ", "");
    let load = g.util.map_or("load ?".into(), |u| format!("{u:.0}%"));
    let heat = g.temp.map_or("heat ?".into(), |t| format!("{t:.0}°C"));
    view! { <span title="How busy the graphics card is, and its heat">{name}" "<span class="mono">{format!("{load} · {heat}")}</span>" "</span> }
}

/// One button, for whichever of the two there is to do. It stays the same element, so it keeps the focus.
#[component]
fn StartOrStop() -> impl IntoView {
    let app = app();
    // Stop also ends whatever is being set up, so it is there whenever there is anything to end.
    let start = app.pick(|s| {
        let testing = s
            .bench
            .as_ref()
            .is_some_and(|b| b.status == BenchStatus::Running);
        let idle = s.server.step.is_empty() && s.profile.applying.is_none() && !testing;
        s.server.phase == Phase::Crashed || (s.server.phase == Phase::Stopped && idle)
    });
    let stopping = app.pick(|s| s.server.phase == Phase::Stopping);
    let act = Memo::new(move |_| if start.get() { "start" } else { "stop" });
    let blocked = Signal::derive(move || {
        if app.state.with(Option::is_none) {
            Some("The state of the server is not known yet.".to_owned())
        } else {
            stopping
                .get()
                .then(|| "The server is already stopping.".to_owned())
        }
    });
    let label = Signal::derive(move || {
        match (act.get(), app.is_busy(act.get())) {
            ("start", false) => "Start server",
            ("start", true) => "Starting…",
            (_, false) => "Stop server",
            (_, true) => "Stopping…",
        }
        .to_owned()
    });
    view! {
        <Act
            act=Signal::derive(move || act.get())
            place=Signal::derive(move || act.get().to_owned())
            class=Signal::derive(move || if start.get() { "primary" } else { "danger" }.to_owned())
            label=label
            blocked=blocked
            run=move |_| {
                let (what, other) = if start.get_untracked() { ("start", "stop") } else { ("stop", "start") };
                app.clear(other);
                app.press(what, &format!("/api/server/{what}"), json!({}), answer_note)
            }
        />
    }
}

/// Address and age of the running server, or what it is busy with.
fn server_info(s: &State) -> String {
    let mut bits = Vec::new();
    if s.server.phase == Phase::Running {
        let loaded = s.models.iter().filter(|m| m.status == "loaded").count();
        bits.push(s.server.url.replace("http://", ""));
        bits.push(format!("{loaded} of {} models loaded", s.server.models_max));
        bits.extend(
            s.server
                .uptime
                .map(|u| format!("up {}", fmt::span(u as f64))),
        );
    }
    bits.extend(Some(s.server.step.clone()).filter(|t| !t.is_empty()));
    bits.join(" · ")
}

/// Requests wait for a slot, and one more slot may help. In every view until it is dismissed.
#[component]
pub fn Advice() -> impl IntoView {
    let app = app();
    let f = app.forms;
    let queues = app.pick(|s| {
        s.models
            .iter()
            .filter(|m| m.status == "loaded")
            .filter_map(|m| {
                let w = &m.stats.as_ref()?.waits;
                Some((m.id.clone(), w.count + u32::from(w.now.is_some())))
            })
            .collect::<HashMap<_, _>>()
    });
    // Old queues are forgotten after a while. What was dismissed goes with them, so a new one is news again.
    Effect::new(move |_| {
        queues.with(|q| {
            let left = |id: &String, n: u32| q.get(id).map_or(n, |now| n.min(*now));
            if f.advice_hidden
                .with_untracked(|h| h.iter().any(|(id, n)| left(id, *n) != *n))
            {
                f.advice_hidden
                    .update(|h| h.iter_mut().for_each(|(id, n)| *n = left(id, *n)));
            }
        })
    });
    let shown = app.pick(move |s| {
        s.models.iter().find_map(|m| {
            let st = m.stats.as_ref().filter(|_| m.status == "loaded")?;
            let w = &st.waits;
            let seen = f.advice_hidden.with(|h| h.get(&m.id).copied().unwrap_or(0));
            (w.count + u32::from(w.now.is_some()) > seen).then(|| {
                // A count of queues, not of requests: one queue may hold several.
                let what = if w.count > 0 {
                    format!(
                        "Requests waited for a free slot {} in the last 5 minutes, the longest about {:.0} s.",
                        fmt::plural(w.count as usize, "time", "times"),
                        w.longest.max(1.0)
                    )
                } else {
                    "A request is waiting now.".to_owned()
                };
                let title = if w.now.is_some() {
                    "Requests are waiting for a free slot"
                } else {
                    "Requests waited for a free slot"
                };
                let adds = m.ctx.map_or(String::new(), |c| {
                    format!(" Each slot adds {} tokens of memory.", fmt::count(c))
                });
                let slots = fmt::plural(st.slots.len(), "slot", "slots");
                let text = format!("{} has {slots}. {what} Give it another slot if requests may run side by side.{adds}", m.id);
                (m.id.clone(), text, title)
            })
        })
    });
    // The words change each second. The buttons must not, or they would lose the focus.
    let id = Memo::new(move |_| shown.get().map(|s| s.0));
    move || {
        id.get().map(|id| {
            let (model, name) = (StoredValue::new(id.clone()), id.clone());
            view! {
                <div id="advice" class="note warn long" role="status" data-id=name>
                    <div>
                        <p class="strong">{move || shown.get().map(|s| s.2)}</p>
                        <p class="small soft">{move || shown.get().map(|s| s.1)}</p>
                    </div>
                    <button type="button" class="primary" data-act="advice-open" data-id=id.clone()
                        on:click=move |_| app.settings(&model.get_value())>"Change slots"</button>
                    <button type="button" data-act="advice-hide" data-id=id
                        on:click=move |_| {
                            let id = model.get_value();
                            let n = queues.with_untracked(|q| q.get(&id).copied().unwrap_or(0));
                            f.advice_hidden.update(|h| { h.insert(id, n); });
                        }>"Dismiss"</button>
                </div>
            }
        })
    }
}

/// A line the server wants the user to read after an action that worked.
pub fn answer_note(v: &serde_json::Value) -> Option<String> {
    v.get("note")
        .and_then(|n| n.as_str())
        .filter(|n| !n.is_empty())
        .map(str::to_owned)
}

/// In the header, so it is there in every view and at every scroll position.
#[component]
fn AllowStrip() -> impl IntoView {
    let app = app();
    let waiting = app.waiting_allow();
    let ids =
        Memo::new(move |_| waiting.with(|w| w.iter().map(|l| l.id.clone()).collect::<Vec<_>>()));
    view! {
        <div class="allow-strip" hidden=move || ids.with(Vec::is_empty)>
            <For each=move || ids.get() key=|id| id.clone() let:id>
                <AllowOne id=id />
            </For>
        </div>
    }
}

#[component]
fn AllowOne(id: String) -> impl IntoView {
    let app = app();
    let find = id.clone();
    let lease = app.pick(move |s| {
        let l = s
            .lease
            .holder
            .iter()
            .chain(&s.lease.queue)
            .find(|l| l.id == find)
            .cloned()
            .unwrap_or_default();
        let name = words::project_name(s, &l.project);
        // What Allow costs the others: the card has one holder at a time.
        let after = match s.lease.holder.as_ref().filter(|h| h.id != l.id) {
            Some(h) => format!(
                " {} has it now; this one starts when that ends.",
                words::project_name(s, &h.project)
            ),
            None => String::new(),
        };
        (l, name, after)
    });
    let slot = StoredValue::new(format!("lease:{id}"));
    let id = StoredValue::new(id);
    let act = move |path: &'static str| {
        app.press(
            &slot.get_value(),
            path,
            json!({"id": id.get_value()}),
            |_| None,
        );
    };
    let about = Signal::derive(move || Some(lease.with(|l| l.1.clone())));
    view! {
        <div class="allow note warn long">
            <p>
                <span role="alert">
                <b>{move || lease.with(|l| l.1.clone())}</b>
                " asks for the graphics card, to set up "
                <b>{move || lease.with(|l| l.0.profile.clone())}</b>
                "."
                {move || lease.with(|l| l.2.clone())}
                {move || lease.with(|l| if l.0.message.is_empty() { String::new() } else { format!(" {}", l.0.message) })}
                </span>
                // It counts each second. Inside the alert it would be read out each time.
                <span class="dim">
                    {move || {
                        let since = lease.with(|l| l.0.since);
                        format!(" Waiting for {}.", fmt::span(app.now.get() - since))
                    }}
                </span>
            </p>
            <div class="row">
                <Act act="allow" id=Some(id.get_value()) place=slot.get_value() class="primary" label="Allow" about=about
                    run=move |_| act("/api/lease/allow") />
                <Act act="deny" id=Some(id.get_value()) place=slot.get_value() label="Deny" about=about
                    run=move |_| act("/api/lease/deny") />
            </div>
            <Notes place=slot.get_value() />
        </div>
    }
}

/// Said once, above everything: the page has lost its source, or its numbers are old.
#[component]
fn Banner() -> impl IntoView {
    let app = app();
    let aged = app.aged();
    let read = app.pick(|s| s.time);
    let trouble = app.pick(|s| match s.server.phase {
        Phase::Crashed => {
            let why = match s.server.message.as_str() {
                "" => "The server stopped unexpectedly.",
                m => m,
            };
            Some(format!("{why} See the Log tab, then press Start server."))
        }
        Phase::Running if s.server.responsive == Some(false) => {
            Some("The server process is running but not answering.".to_owned())
        }
        _ => None,
    });
    let text = Memo::new(move |_| {
        let seen = app.state.with(Option::is_some);
        let old = aged.get().filter(|_| seen).map(|a| {
            let from = format!("Everything below is from {}", fmt::clock(read.get(), true));
            (from, format!(", {} ago.", fmt::span(a as f64)))
        });
        match (app.link.get(), old) {
            (Link::Down(why), old) => {
                let what = if why == crate::net::NO_ANSWER {
                    "Launcher offline. Start llama-dash, then this page reconnects by itself."
                        .to_owned()
                } else {
                    why
                };
                let (from, age) = old.unwrap_or_default();
                Some((format!("{what} {from}"), age))
            }
            (_, Some((from, age))) => Some((format!("No new readings. {from}"), age)),
            _ => trouble.get().map(|t| (t, String::new())),
        }
    });
    let said = Memo::new(move |_| text.with(|t| t.as_ref().map(|t| t.0.clone())));
    view! {
        <div id="banner" class="note error" hidden=move || text.with(Option::is_none)>
            // The age counts up each second. Announcing that would never end.
            <p><span role="alert">{move || said.get()}</span><span>{move || text.get().map(|t| t.1)}</span></p>
        </div>
    }
}

/// The tab's own title, for when the page is behind another window.
pub fn follow_title() {
    let app = app();
    let waiting = app.waiting_allow();
    let phase = app.pick(|s| s.server.phase);
    let title = Memo::new(move |_| {
        let n = waiting.with(Vec::len);
        let what = match (n, app.link.get(), phase.get()) {
            (1.., _, _) => "Allow? ",
            (_, Link::Down(_), _) => "Offline: ",
            (_, _, Phase::Crashed) => "Stopped unexpectedly: ",
            _ => "",
        };
        format!("{what}Llama dashboard")
    });
    Effect::new(move |_| document().set_title(&title.get()));
}
