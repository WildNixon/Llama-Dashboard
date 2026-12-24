//! The first view: is it working, what is it doing, does anything need me. Then the card, the models, the queue.
use crate::{app::*, calls::CallTable, fmt, models::Models, parts::*, profile::Profiles, words};
use dash_types::*;
use leptos::{html, prelude::*};
use serde_json::json;

#[component]
pub fn Now() -> impl IntoView {
    view! {
        <Summary />
        <Card />
        <Profiles />
        <Models full=true />
        <Running />
        <Queue />
        <WatchedServers />
        <RecentCalls />
        <ServerLog />
    }
}

#[component]
fn Summary() -> impl IntoView {
    let app = app();
    let aged = app.is_aged();
    let working = app.pick(words::working);
    let doing = app.pick(words::happening);
    let holder = Memo::new(move |_| {
        app.state
            .with(|s| s.as_ref().and_then(|s| words::holder(s, app.now.get())))
    });
    let findings = app.pick(|s| {
        let mut f = s.findings.clone();
        f.sort_by_key(|f| std::cmp::Reverse(f.severity));
        f
    });
    let notices = app.pick(|s| s.notices.clone());
    let waiting = app.waiting_allow();
    let inexact = app.pick(|s| s.ready && !s.calls_exact);
    let info = app.pick(crate::top::server_info);
    let calm = Memo::new(move |_| {
        findings.with(Vec::is_empty)
            && notices.with(Vec::is_empty)
            && waiting.with(Vec::is_empty)
            && !inexact.get()
            && working.with(|w| w.0 != "bad")
    });
    // The seconds of an old reading are in the banner. Here it is enough to say that this was, not is.
    let then =
        move |live: &'static str, old: &'static str| move || if aged.get() { old } else { live };
    view! {
        <section class="summary" aria-label="At a glance">
            <dl>
                <dt>{then("Is it working?", "Was it working?")}</dt>
                <dd id="sum-working"><span class=move || format!("say {}", working.get().0)>{move || working.get().1}</span>
                    <p class="only-small dim mono">{move || info.get()}</p></dd>
                <dt>{then("What is it doing?", "What was it doing?")}</dt>
                <dd id="sum-doing">
                    {move || doing.get().into_iter().map(|l| view! { <p>{l}</p> }).collect_view()}
                    {move || holder.get().map(|h| view! { <p>{h}</p> })}
                </dd>
                <dt>"Does anything need me?"</dt>
                <dd id="sum-needs">
                    {move || {
                        let n = waiting.with(Vec::len);
                        (n > 0).then(|| view! {
                            <p class="say read">
                                {if n == 1 { "Yes. A project waits for your Allow, at the top of the page.".to_owned() }
                                    else { format!("Yes. {n} projects wait for your Allow, at the top of the page.") }}
                            </p>
                        })
                    }}
                    {move || calm.get().then(|| view! { <p>{then("No.", "Not at that time.")}</p> })}
                    {move || (working.with(|w| w.0 == "bad")).then(|| view! {
                        <p>"Yes. See the server log below, then press Start server or load the model again."</p>
                    })}
                    {move || inexact.get().then(|| view! {
                        <p>"Calls are being worked out from counters, not read from the server log. Some may be missing or joined together."</p>
                    })}
                    <ul class="findings">
                        {move || findings.get().into_iter().map(finding).collect_view()}
                    </ul>
                    {move || notices.get().into_iter().map(|n| view! { <p>{n}</p> }).collect_view()}
                </dd>
            </dl>
        </section>
    }
}

pub fn finding(f: Finding) -> impl IntoView {
    let (look, word) = words::severity(f.severity);
    let about = [f.model, f.project]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(", ");
    view! {
        <li data-finding=f.id>
            <b class=format!("say {look}")>{word}": "</b>
            <b>{f.title}</b>
            {(!about.is_empty()).then(|| view! { <span class="dim">" ("{about}")"</span> })}
            <br />
            {f.evidence}
            {(!f.suggestion.is_empty()).then(|| view! { <span>" "<b>"Try: "</b>{f.suggestion}</span> })}
        </li>
    }
}

#[component]
fn Card() -> impl IntoView {
    let gpus = app().pick(|s| (s.ready, s.gpu.clone()));
    view! {
        <section aria-labelledby="h-card">
            <h2 id="h-card">"Graphics card"</h2>
            {move || match gpus.get() {
                (_, Some(list)) if !list.is_empty() => list.into_iter().map(card).collect_view().into_any(),
                (false, _) => view! { <p class="dim">"Not read yet."</p> }.into_any(),
                _ => view! { <p class="dim">"GPU stats unavailable. The driver did not answer."</p> }.into_any(),
            }}
        </section>
    }
}

fn card(g: Gpu) -> impl IntoView {
    let used = match (g.used_mib, g.total_mib) {
        (Some(u), Some(t)) => format!("{:.1} / {:.1} GB", u / 1024.0, t / 1024.0),
        (Some(u), None) => fmt::gb(u),
        _ => "not known".into(),
    };
    let share = g
        .used_mib
        .zip(g.total_mib)
        .filter(|(_, t)| *t > 0.0)
        .map(|(u, t)| u / t);
    let free = g
        .used_mib
        .zip(g.total_mib)
        .map(|(u, t)| format!("{} free", fmt::mem((t - u).max(0.0))));
    view! {
        <div class="facts gpu">
            <span class="dim">{g.name.replace("NVIDIA GeForce ", "")}</span>
            <span>"Memory "<b id="vram">{used}</b></span>
            {share.map(|s| view! { <Bar share=Signal::stored(s) label="Card memory used" /> })}
            {free.map(|f| view! { <span>{f}</span> })}
            <span>"Load "<b>{g.util.map_or("not known".into(), |u| format!("{u:.0}%"))}</b></span>
            <span>"Heat "<b>{g.temp.map_or("not known".into(), |t| format!("{t:.0} °C"))}</b></span>
        </div>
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
        <section aria-labelledby="h-running">
            <h2 id="h-running">{move || if aged.get() { "Running at that time" } else { "Running now" }}</h2>
            {move || ids.with(Vec::is_empty).then(|| view! {
                <p class="dim">{if up.get() { "No model is loaded. Press Load on a model." } else { "The server is not running." }}</p>
            })}
            <div class="models-live">
                <For each=move || ids.get() key=|id| id.clone() let:id>
                    <Live id=id />
                </For>
            </div>
        </section>
    }
}

#[component]
fn Live(id: String) -> impl IntoView {
    let app = app();
    let aged = app.is_aged();
    let find = id.clone();
    let m = app.pick(move |s| {
        s.models
            .iter()
            .find(|m| m.id == find)
            .cloned()
            .unwrap_or_default()
    });
    let detail = move || {
        let m = m.get();
        if m.status != "loaded" {
            let text = if m.status == "loading" {
                "Loading into memory…"
            } else {
                "Unloading…"
            };
            return view! { <p class="dim">{text}</p> }.into_any();
        }
        let silent = m.activity == Some(Activity::NotAnswering);
        let memory = m.vram_dedicated_mib.map(|v| {
            let spill = m.vram_shared_mib.unwrap_or(0.0);
            format!(
                "{} on the card, {} spilled to system memory",
                fmt::mem(v),
                fmt::mem(spill)
            )
        });
        let limit = m.speed.as_ref().map(|s| {
            format!(
                "Last call ran at {}% of the most this card's memory allows ({} of {} tok/s).",
                fmt::short(s.percent.round()),
                fmt::short(s.last_tps),
                fmt::short(s.limit_tps)
            )
        });
        view! {
            {match m.stats.clone() {
                None => view! { <p class="dim">"No activity data."</p> }.into_any(),
                Some(st) => stats(st, silent, aged.get()).into_any(),
            }}
            {memory.map(|t| view! { <p>{t}</p> })}
            {limit.map(|t| view! { <p>{t}</p> })}
        }
        .into_any()
    };
    let title = id.clone();
    view! {
        <div class="live" data-id=id>
            <h3>
                <span class="name">{title}</span>
                " "
                <Pill badge=Signal::derive(move || m.with(words::model)) />
                <span class="dim mono">
                    {move || m.with(|m| m.ctx.map(|c| format!("ctx {c} · {} slot{}", words::slots(m.slots_conf), if m.slots_conf == Some(1) { "" } else { "s" })))}
                </span>
            </h3>
            {detail}
        </div>
    }
}

fn stats(s: Stats, silent: bool, aged: bool) -> impl IntoView {
    let old = silent || aged;
    let now = match (old, s.busy) {
        (true, _) => "not known".to_owned(),
        (_, 0) => "idle".into(),
        _ if s.tps_live > 0.0 => format!("{} tok/s", fmt::short(s.tps_live)),
        _ => "no output yet".into(),
    };
    let last = if s.tps_avg > 0.0 {
        format!("{} tok/s", fmt::short(s.tps_avg))
    } else {
        "none yet".into()
    };
    view! {
        <div class="facts">
            <span>"Now "<b>{now}</b></span>
            <span>"Last call "<b>{last}</b></span>
            {(!old).then(|| view! { <span>"Busy slots "<b>{format!("{}/{}", s.busy, s.slots.len())}</b></span> })}
            {(s.deferred > 0).then(|| view! { <span>"Queued "<b>{s.deferred}</b></span> })}
            <span class="dim">{format!("in {} · out {} tokens", fmt::count(s.tokens_in), fmt::count(s.tokens_out))}</span>
            {old.then(|| view! { <span class="say read">{words::stats_line(&s)}</span> })}
        </div>
        {if old {
            view! { <p class="dim">"Slot details are left out until the model answers again."</p> }.into_any()
        } else if !s.slots_ok {
            view! { <p class="dim">"Slot details are not available from this server."</p> }.into_any()
        } else {
            s.slots.into_iter().map(slot).collect_view().into_any()
        }}
    }
}

fn slot(s: Slot) -> impl IntoView {
    let a = if s.busy && s.activity == Activity::Idle {
        Activity::Generating
    } else {
        s.activity
    };
    let (look, word) = words::doing(a, s.prompt_progress);
    let used = if s.n_ctx > 0 {
        s.ctx_used as f64 / s.n_ctx as f64
    } else {
        0.0
    };
    let work = match a {
        Activity::Reading if s.prompt_total > 0 => {
            format!(
                "{} of {} prompt tokens · ",
                fmt::count(s.prompt_done),
                fmt::count(s.prompt_total)
            )
        }
        Activity::Generating => {
            let left = s.remaining.filter(|r| *r >= 0).map_or(String::new(), |r| {
                format!(", at most {} more", fmt::count(r as u64))
            });
            format!(
                "{} tok{left} · {} tok/s · ",
                fmt::count(s.decoded),
                fmt::short(s.tps)
            )
        }
        _ => String::new(),
    };
    view! {
        <div class="slot">
            <span class="dim">"slot "{s.id}</span>
            <span class=format!("say {look}")>{word}</span>
            <Bar share=Signal::stored(used) label="Context used" />
            <span class="dim">{work}"ctx "{fmt::count(s.ctx_used)}"/"{fmt::count(s.n_ctx)}</span>
        </div>
    }
}

/// Who holds the card and who waits for it. Allow and Deny are at the top of the page, once.
#[component]
pub fn Queue() -> impl IntoView {
    let app = app();
    let ids = app.pick(|s| {
        s.lease
            .holder
            .iter()
            .chain(&s.lease.queue)
            .map(|l| l.id.clone())
            .collect::<Vec<_>>()
    });
    view! {
        <section aria-labelledby="h-queue">
            <h2 id="h-queue">"Queue for the card"</h2>
            {move || ids.with(Vec::is_empty).then(|| view! { <p class="dim">"The card is free. No project is waiting."</p> })}
            <ol class="queue">
                <For each=move || ids.get() key=|id| id.clone() let:id>
                    <QueueRow id=id />
                </For>
            </ol>
        </section>
    }
}

#[component]
fn QueueRow(id: String) -> impl IntoView {
    let app = app();
    let find = id.clone();
    let row = app.pick(move |s| {
        let l = s
            .lease
            .holder
            .iter()
            .chain(&s.lease.queue)
            .find(|l| l.id == find)
            .cloned()
            .unwrap_or_default();
        let name = words::project_name(s, &l.project);
        let holds = s.lease.holder.as_ref().is_some_and(|h| h.id == find);
        (l, name, holds)
    });
    let slot = StoredValue::new(format!("lease:{id}"));
    let id = StoredValue::new(id);
    let about = Signal::derive(move || Some(row.with(|r| r.1.clone())));
    let status = Memo::new(move |_| row.with(|r| r.0.status));
    let button = move || {
        match (status.get(), row.with(|r| r.2)) {
        (LeaseStatus::NeedsAllow, _) => view! { <span class="dim">"Allow or Deny at the top of the page"</span> }.into_any(),
        (_, true) => view! {
            <Act act="release" id=Some(id.get_value()) place=slot.get_value() label="Release" about=about
                title="End this project's hold on the card. Its models stay loaded until someone needs the card."
                run=move |_| app.press(&slot.get_value(), "/api/lease/release", json!({"id": id.get_value()}), |_| None) />
        }.into_any(),
        _ => view! {
            <Act act="deny" id=Some(id.get_value()) place=slot.get_value() label="Deny" about=about
                title="Take this project out of the queue"
                run=move |_| app.press(&slot.get_value(), "/api/lease/deny", json!({"id": id.get_value()}), |_| None) />
        }.into_any(),
    }
    };
    view! {
        <li data-id=id.get_value()>
            <div class="row">
                <b>{move || row.with(|r| r.1.clone())}</b>
                <span>{move || row.with(|r| r.0.profile.clone())}</span>
                <Pill badge=Signal::derive(move || {
                    let (l, _, _) = row.get();
                    let (look, word) = words::lease(l.status);
                    (look, l.place.filter(|_| l.status == LeaseStatus::Queued).map_or(word.clone(), |p| format!("{word}, place {p}")))
                }) />
                <span class="grow"></span>
                {button}
            </div>
            <p class="dim">
                {move || {
                    let (l, _, _) = row.get();
                    let now = app.now.get();
                    let mut bits = vec![format!("for {}", fmt::span(now - l.since))];
                    bits.extend(l.implicit.then(|| "set up from this page or by the old address".to_owned()));
                    bits.extend(l.expires.filter(|_| l.status == LeaseStatus::Active).map(|e| format!("ends in {} unless it is used", fmt::span(e - now))));
                    bits.extend(l.run_id.map(|r| format!("run {r}")));
                    bits.extend(Some(l.message).filter(|m| !m.is_empty()));
                    bits.join(" · ")
                }}
            </p>
            <Show when=move || status.get() != LeaseStatus::NeedsAllow>
                <Notes place=slot.get_value() />
            </Show>
        </li>
    }
}

#[component]
fn WatchedServers() -> impl IntoView {
    let app = app();
    let ports = app.pick(|s| s.watched.iter().map(|w| w.port).collect::<Vec<_>>());
    view! {
        <section aria-labelledby="h-watched" hidden=move || ports.with(Vec::is_empty)>
            <h2 id="h-watched">"Watched servers"</h2>
            <table class="stack">
                <thead><tr><th>"Port"</th><th>"Name"</th><th>"Status"</th><th>"Model"</th><th>"Activity"</th>
                    <th><span class="hidden">"Actions"</span></th></tr></thead>
                <tbody>
                    <For each=move || ports.get() key=|p| *p let:port><WatchedRow port=port /></For>
                </tbody>
            </table>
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
    let activity = move || {
        let w = w.get();
        let Some(st) = w.stats.filter(|_| w.up && w.llama) else {
            return String::new();
        };
        if st.busy > 0 {
            format!(
                "{}/{} slots busy · {} tok/s",
                st.busy,
                st.slots.len(),
                fmt::short(st.tps_live)
            )
        } else if st.slots_ok {
            let last = if st.tps_avg > 0.0 {
                format!(" · last call {} tok/s", fmt::short(st.tps_avg))
            } else {
                String::new()
            };
            format!(
                "{} idle{last}",
                fmt::plural(st.slots.len(), "slot", "slots")
            )
        } else {
            String::new()
        }
    };
    view! {
        <tr data-id=port.to_string()>
            <td class="mono" data-label="Port">{port.to_string()}</td>
            <td data-label="Name">
                {move || w.with(|w| w.name.clone())}
                {move || w.with(|w| (!w.group.is_empty()).then(|| view! { <span class="tag">{w.group.clone()}</span> }))}
            </td>
            <td data-label="Status"><Pill badge=Signal::derive(move || w.with(words::watched)) /></td>
            <td class="name" data-label="Model">{move || w.with(|w| w.model.clone().unwrap_or_else(|| w.note.clone()))}</td>
            <td data-label="Activity">{activity}</td>
            <td class="act">
                <Act act="watched-stop" id=Some(port.to_string()) place=slot.clone() class="danger" label="Stop"
                    about=Some(format!("the server on port {port}"))
                    blocked=Signal::derive(move || w.with(|w| match (w.up, w.llama) {
                        (false, _) => Some("Nothing runs on this port.".to_owned()),
                        (_, false) => Some("Another program uses this port. It is left alone.".to_owned()),
                        _ => None,
                    }))
                    run=move |_| app.press(&press_slot, "/api/watched/stop", json!({"port": port}), answer) />
                <Notes place=slot />
            </td>
        </tr>
    }
}

fn answer(v: &serde_json::Value) -> Option<String> {
    let already = v.get("already").and_then(|a| a.as_bool()) == Some(true);
    already.then(|| "It had already stopped.".to_owned())
}

#[component]
fn RecentCalls() -> impl IntoView {
    let calls = app().pick(|s| s.calls.iter().rev().cloned().collect::<Vec<_>>());
    view! {
        <section aria-labelledby="h-calls">
            <h2 id="h-calls">"Recent calls"</h2>
            <CallTable calls=calls />
            {move || if calls.with(Vec::is_empty) {
                view! { <p class="dim">"No finished calls yet."</p> }.into_any()
            } else {
                view! { <p><a href="#calls">"All calls"</a></p> }.into_any()
            }}
        </section>
    }
}

#[component]
fn ServerLog() -> impl IntoView {
    let log = app().pick(|s| s.log.join("\n"));
    let node = NodeRef::<html::Pre>::new();
    // The end stays in sight only for a reader who is at the end.
    Effect::new(move |_| {
        let text = log.get();
        let Some(pre) = node.get() else { return };
        let at_end = pre.scroll_top() + pre.client_height() >= pre.scroll_height() - 30;
        pre.set_text_content(Some(&text));
        if at_end {
            pre.set_scroll_top(pre.scroll_height());
        }
    });
    view! {
        <section aria-labelledby="h-log">
            <h2 id="h-log">"Server log"</h2>
            <pre id="log" node_ref=node tabindex="0" role="region" aria-labelledby="h-log"></pre>
        </section>
    }
}
