//! Finished, refused and failed calls.
use crate::{app::*, fmt, parts::*, words};
use dash_types::*;
use leptos::{prelude::*, task::spawn_local};
use serde::Deserialize;

const PAGE: usize = 20;
/// So many rows stay by themselves. New calls push the oldest out, or a night would fill the page.
const KEEP: usize = 200;

/// `full` adds the columns of the performance view.
#[component]
pub fn CallTable(
    #[prop(into)] calls: Signal<Vec<Call>>,
    #[prop(optional)] full: bool,
) -> impl IntoView {
    view! {
        <div class="tbl" class:early=full hidden=move || calls.with(Vec::is_empty)>
            <table class="fold calls">
                <thead><tr><th>"Time"</th><th>"Model"</th>
                    <th class="r" title="New prompt tokens, without the reused ones">"Prompt tokens"</th>
                    {full.then(|| view! { <th class="r" title="Prompt tokens kept from the call before">"From cache"</th> })}
                    <th class="r">"Output tokens"</th><th class="r">"Reading"</th>
                    {full.then(|| view! { <th class="r">"Writing"</th> })}
                    <th class="r">"Total"</th><th class="r">"Speed"</th>
                    {if full { view! { <th>"Result"</th> }.into_any() } else { view! { <th>"Reading / writing"</th> }.into_any() }}
                </tr></thead>
                <tbody>
                    <For each=move || calls.get() key=|c| (c.id, c.ts.to_bits(), c.status) let:c>{row(c, full)}</For>
                </tbody>
            </table>
        </div>
    }
}

fn row(c: Call, full: bool) -> impl IntoView {
    let (look, word) = words::call(c.status);
    let bad = matches!(c.status, CallStatus::Rejected | CallStatus::Error);
    let known = c.tokens_known;
    let first = c.ttft_ms.map(|t| {
        format!(
            "first token {}{}",
            if c.ttft_exact { "" } else { "about " },
            fmt::ms(t)
        )
    });
    let drafts = c.draft_tokens.filter(|d| *d > 0).map(|d| {
        format!(
            "{} of {d} drafted tokens kept",
            c.draft_accepted.unwrap_or(0)
        )
    });
    let source = match c.source {
        CallSource::Counter => Some("from counters".to_owned()),
        _ => c.caught_up.then(|| "read from the log later".to_owned()),
    };
    let who = c
        .project
        .map(|p| c.profile.map_or(p.clone(), |f| format!("{p}, {f}")));
    let more = [who, first, drafts, source].into_iter().flatten();
    let more = full.then(|| more.collect::<Vec<_>>().join(" · "));
    let why: Vec<String> = [
        c.reason,
        (!known).then(|| words::why_not_known(c.status).to_owned()),
    ]
    .into_iter()
    .flatten()
    .collect();
    // A short table has no column for the result, so what went wrong stands under the model.
    let result = view! {
        <span class="any">
            {if full { view! { <span class=format!("say {look}")>{word.clone()}</span> }.into_any() }
                else { (c.status != CallStatus::Ok).then(|| view! { <span class="under"><b class=look>{word.clone()}</b></span> }).into_any() }}
            {why.into_iter().map(|w| view! { <span class="under why">{w}</span> }).collect_view()}
        </span>
    };
    let tokens = move |n: u64| words::tokens(known, n);
    // The log gives no times either for a call that broke off.
    let secs = move |s: f64| {
        if known || s > 0.0 {
            fmt::secs(s)
        } else {
            words::NOT_KNOWN.to_owned()
        }
    };
    let speed = if known {
        c.gen_tps.and_then(words::some_speed)
    } else {
        Some(words::NOT_KNOWN.to_owned())
    };
    let split = (c.total_s > 0.0 && c.prompt_s + c.gen_s > 0.0).then(|| {
        let read = share(c.prompt_s, c.prompt_s + c.gen_s);
        bar(
            vec![(read, "f-read"), (100.0 - read, "f-write rest")],
            format!("{read:.0}% reading, {:.0}% writing", 100.0 - read),
        )
    });
    let when = if full {
        c.time.replace('T', " ")
    } else {
        c.time
            .split_once('T')
            .map_or(c.time.clone(), |t| t.1.to_owned())
    };
    let (under, last) = if full {
        (
            None,
            view! { <td data-label="Result">{result}</td> }.into_any(),
        )
    } else {
        (
            Some(result),
            view! { <td class="wide" data-label="Reading / writing">{split}</td> }.into_any(),
        )
    };
    let cached = c.cached_tokens.map_or(
        if known { "–" } else { words::NOT_KNOWN }.to_owned(),
        fmt::count,
    );
    view! {
        <tr class:refused=bad class:lost=!known data-status=word data-id=c.id.to_string()>
            <td class="mono" data-label="Time">{when}</td>
            <th scope="row" data-label="Model">{c.model}{more.map(|m| view! { <span class="under">{m}</span> })}{under}</th>
            <td class="r" data-label="Prompt tokens">{tokens(c.prompt_tokens)}</td>
            {full.then(|| view! { <td class="r" data-label="From cache">{cached}</td> })}
            <td class="r" data-label="Output tokens">{tokens(c.out_tokens)}</td>
            <td class="r" data-label="Reading">{secs(c.prompt_s)}</td>
            {full.then(|| view! { <td class="r" data-label="Writing">{secs(c.gen_s)}</td> })}
            <td class="r" data-label="Total">{secs(c.total_s)}</td>
            <td class="r" data-label="Speed">{speed}</td>
            {last}
        </tr>
    }
}

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub struct Rows {
    pub calls: Vec<Call>,
}

#[component]
pub fn Calls(model: Memo<String>) -> impl IntoView {
    let app = app();
    let any = || RwSignal::new(String::new());
    let (project, status) = (any(), any());
    let query = Memo::new(move |_| {
        let mut q = format!("/api/calls?n={PAGE}");
        for (name, value) in [
            ("project", project.get()),
            ("model", model.get()),
            ("status", status.get()),
        ] {
            if !value.is_empty() {
                q.push_str(&format!("&{name}={}", fmt::url(&value)));
            }
        }
        q
    });
    let newest = app.pick(|s| s.calls.last().map(|c| c.id));
    let turn = StoredValue::new(0_u64);
    let page = fetched::<Rows>(
        move || Some(query.get()),
        move || {
            newest.get();
            turn.update_value(|n| *n += 1);
            turn.get_value()
        },
    );
    // Older pages, asked for by hand. New calls are put on top without losing them.
    let shown = RwSignal::new(Vec::<Call>::new());
    let end = RwSignal::new(false);
    // More than that only as far as the user has asked for older ones.
    let limit = StoredValue::new(KEEP);
    let shown_query = RwSignal::new(String::new());
    Effect::new(move |_| {
        let Some(rows) = page.data.get() else { return };
        let q = query.get_untracked();
        let fresh = shown_query.with_untracked(|s| *s != q);
        shown_query.set(q);
        let short = rows.calls.len() < PAGE;
        shown.update(|all| {
            // A full page that does not reach what is shown means that calls between the two are missing.
            let hole = !short
                && !all.is_empty()
                && !rows.calls.iter().any(|c| all.iter().any(|a| a.id == c.id));
            if fresh || hole {
                all.clear();
                end.set(short);
                limit.set_value(KEEP);
            }
            merge(all, rows.calls);
            if all.len() > limit.get_value() {
                all.truncate(limit.get_value());
                end.set(false);
            }
        });
    });
    let filtered =
        Memo::new(move |_| !project.with(String::is_empty) || !status.with(String::is_empty));
    let fetching = RwSignal::new(false);
    let older = move |_| {
        let Some(last) = shown.with_untracked(|s| s.last().map(|c| c.id)) else {
            return;
        };
        if fetching.get_untracked() {
            return;
        }
        fetching.set(true);
        let q = query.get_untracked();
        spawn_local(async move {
            let answer = crate::net::get::<Rows>(&format!("{q}&before={last}"), 20_000).await;
            fetching.try_set(false);
            if query.try_get_untracked().as_ref() != Some(&q) {
                return;
            }
            match answer {
                Ok(rows) => {
                    end.try_set(rows.calls.len() < PAGE);
                    shown.try_update(|all| {
                        merge(all, rows.calls);
                        limit.set_value(all.len().max(KEEP));
                    });
                    page.error.try_set(None);
                }
                Err(e) => {
                    page.error.try_set(Some(e));
                }
            }
        });
    };
    let projects = app.pick(|s| {
        std::iter::once((String::new(), "All projects".to_owned()))
            .chain(s.projects.iter().map(|p| {
                (
                    p.id.clone(),
                    if p.name.is_empty() {
                        p.id.clone()
                    } else {
                        p.name.clone()
                    },
                )
            }))
            .collect::<Vec<_>>()
    });
    let statuses = Signal::stored(
        [
            ("", "All results"),
            ("ok", "ok"),
            ("rejected", "rejected"),
            ("error", "error"),
            ("cancelled", "cancelled"),
            ("truncated", "cut short"),
        ]
        .map(|(v, w)| (v.to_owned(), w.to_owned()))
        .to_vec(),
    );
    view! {
        <section class="card pile near" aria-labelledby="h-all-calls">
            <div class="row low">
                <h3 id="h-all-calls" class="grow">"Calls"</h3>
                <Choice label="Project" name="project" value=project options=projects />
                <Choice label="Result" name="status" value=status options=statuses />
            </div>
            <Fetching from=page />
            {move || (page.data.with(Option::is_some) && shown.with(Vec::is_empty) && !page.loading.get()).then(|| view! {
                <p class="empty">{if filtered.get() { "No calls match." } else { "No finished calls for this model yet." }}</p>
            })}
            <div class:loading=move || shown_query.get() != query.get()><CallTable calls=shown full=true /></div>
            <Show when=move || !shown.with(Vec::is_empty)>
                {move || if end.get() {
                    view! { <p class="empty">"That is all of them."</p> }.into_any()
                } else {
                    view! {
                        <button type="button" data-act="older" aria-busy=move || fetching.get().to_string() on:click=older>
                            {move || if fetching.get() { "Loading…" } else { "Show older calls" }}
                        </button>
                    }.into_any()
                }}
            </Show>
        </section>
    }
}

/// Newest first, each call once.
fn merge(all: &mut Vec<Call>, more: Vec<Call>) {
    all.extend(more);
    all.sort_by_key(|c| std::cmp::Reverse(c.id));
    all.dedup_by_key(|c| c.id);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_join_without_repeats() {
        let c = |id| Call {
            id,
            ..Default::default()
        };
        let mut all = vec![c(9), c(8), c(7)];
        merge(&mut all, vec![c(8), c(10), c(6)]);
        assert_eq!(
            all.iter().map(|c| c.id).collect::<Vec<_>>(),
            [10, 9, 8, 7, 6]
        );
    }
}
