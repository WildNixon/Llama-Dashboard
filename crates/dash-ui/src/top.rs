//! What stays on the page in every view: is it working, does anything wait for the user, where to go.
use crate::{app::*, fmt, parts::*, words};
use dash_types::*;
use leptos::prelude::*;
use serde_json::json;

#[component]
pub fn Top() -> impl IntoView {
    let app = app();
    let aged = app.is_aged();
    let seen = Memo::new(move |_| app.state.with(Option::is_some));
    let phase = app.pick(|s| s.server.phase);
    let pill = Signal::derive(move || match (app.link.get(), seen.get()) {
        (Link::Down(_), _) => ("bad", "launcher offline".to_owned()),
        (_, false) => ("off", "connecting".to_owned()),
        _ => words::phase(phase.get()),
    });
    let start_blocked = app.pick(|s| {
        let why = match s.server.phase {
            Phase::Stopped | Phase::Crashed => return None,
            Phase::Starting => "The server is already starting.",
            Phase::Running => "The server is already running.",
            Phase::Stopping => "The server is still stopping.",
        };
        Some(why.to_owned())
    });
    // Stop also ends whatever is being set up, so it is there whenever there is anything to end.
    let stop_blocked = app.pick(|s| {
        let testing = s
            .bench
            .as_ref()
            .is_some_and(|b| b.status == BenchStatus::Running);
        let idle = s.server.step.is_empty() && s.profile.applying.is_none() && !testing;
        match s.server.phase {
            Phase::Stopped if idle => Some("The server is not running.".to_owned()),
            Phase::Stopping => Some("The server is already stopping.".to_owned()),
            _ => None,
        }
    });
    let info = app.pick(server_info);
    let starting = Memo::new(move |_| app.is_busy("start"));
    let stopping = Memo::new(move |_| app.is_busy("stop"));
    view! {
        <header>
            <div class="bar-top">
                <h1>"Llama dashboard"</h1>
                <span class="server" data-phase=move || pill.get().1>
                    // The pill in the header names the link, which is known now, whatever the age of the numbers.
                    <span class=move || format!("pill {}", if aged.get() && pill.get().0 != "bad" { "off" } else { pill.get().0 })>
                        <span class="dot" aria-hidden="true"></span>
                        <span>
                            {move || {
                                let word = pill.get().1;
                                if aged.get() && !matches!(app.link.get(), Link::Down(_)) { format!("was {word}") } else { word }
                            }}
                        </span>
                    </span>
                </span>
                <div class="row">
                    <Act
                        act="start"
                        place="start"
                        class="primary"
                        label=Signal::derive(move || if starting.get() { "Starting…" } else { "Start server" }.to_owned())
                        blocked=Signal::derive(move || start_blocked.get())
                        run=move |_| {
                            app.clear("stop");
                            app.press("start", "/api/server/start", json!({}), answer_note)
                        }
                    />
                    <Act
                        act="stop"
                        place="stop"
                        class="danger"
                        label=Signal::derive(move || if stopping.get() { "Stopping…" } else { "Stop server" }.to_owned())
                        blocked=Signal::derive(move || stop_blocked.get())
                        run=move |_| {
                            app.clear("start");
                            app.press("stop", "/api/server/stop", json!({}), answer_note)
                        }
                    />
                </div>
                <span class="dim mono info">{move || info.get()}</span>
            </div>
            <Notes place="start" />
            <Notes place="stop" />
            <Banner />
            <AllowStrip />
            <nav aria-label="Views">
                {Screen::ALL
                    .map(|(v, id, name)| {
                        view! {
                            <a href=format!("#{id}") aria-current=move || (app.view.get() == v).then_some("page")>
                                {name}
                            </a>
                        }
                    })}
            </nav>
        </header>
    }
}

/// Address, process and age of the running server.
pub fn server_info(s: &State) -> String {
    if s.server.phase != Phase::Running {
        return String::new();
    }
    let loaded = s.models.iter().filter(|m| m.status == "loaded").count();
    let mut bits = vec![s.server.url.clone()];
    bits.extend(s.server.pid.map(|p| format!("pid {p}")));
    bits.push(format!("{loaded}/{} loaded", s.server.models_max));
    bits.extend(
        s.server
            .uptime
            .map(|u| format!("up {}", fmt::span(u as f64))),
    );
    bits.extend(s.server.build.as_ref().map(|b| format!("llama.cpp {b}")));
    bits.join("  ")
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
        <div class="allow-strip" class:open=move || !ids.with(Vec::is_empty)>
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
        <div class="allow" role="alert">
            <p>
                <b>{move || lease.with(|l| l.1.clone())}</b>
                " asks for the graphics card, to set up "
                <b>{move || lease.with(|l| l.0.profile.clone())}</b>
                "."
                {move || lease.with(|l| l.2.clone())}
                {move || lease.with(|l| if l.0.message.is_empty() { String::new() } else { format!(" {}", l.0.message) })}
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
    let text = Memo::new(move |_| {
        let seen = app.state.with(Option::is_some);
        let old = aged.get().filter(|_| seen).map(|a| {
            format!(
                "Everything below is from {}, {} ago.",
                fmt::clock(read.get(), true),
                fmt::span(a as f64)
            )
        });
        match (app.link.get(), old) {
            (Link::Down(why), old) => {
                let what = if why == crate::net::NO_ANSWER {
                    "Launcher offline. Start llama-dash, then this page reconnects by itself."
                        .to_owned()
                } else {
                    why
                };
                Some(format!("{what} {}", old.unwrap_or_default()))
            }
            (_, Some(old)) => Some(format!("No new readings. {old}")),
            _ => None,
        }
    });
    let shown = Memo::new(move |_| text.with(Option::is_some));
    view! {
        <div id="banner" class:show=move || shown.get() role="alert">
            // The age counts up each second. Announcing that would never end.
            <span aria-live="off">{move || text.get().unwrap_or_default()}</span>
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
