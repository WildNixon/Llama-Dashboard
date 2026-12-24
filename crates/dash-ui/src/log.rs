//! What the dashboard did, and what the server wrote.
use crate::{app::*, parts::*};
use leptos::{html, prelude::*};
use std::collections::HashMap;

/// What a line of the server's output is about. One line may be several things.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Kind {
    bad: bool,
    warn: bool,
    load: bool,
    request: bool,
}

fn kind(line: &str) -> Kind {
    let low = line.to_lowercase();
    let words: Vec<&str> = low
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|w| !w.is_empty())
        .collect();
    let any = |list: &[&str]| words.iter().any(|w| list.contains(w));
    let bad = any(&[
        "error",
        "errors",
        "fail",
        "failed",
        "failure",
        "fatal",
        "exception",
        "cannot",
    ]) || ["exited with", "out of memory", "could not"]
        .iter()
        .any(|p| low.contains(p));
    let slot = any(&["slot", "slots"]);
    Kind {
        bad,
        warn: !bad
            && (any(&["warn", "warning", "deferred", "timeout"]) || low.contains("no free slot")),
        load: !slot
            && any(&[
                "load",
                "loading",
                "loaded",
                "unload",
                "unloading",
                "unloaded",
                "model",
                "mmproj",
                "gguf",
            ]),
        request: slot
            || any(&["task", "request", "prompt", "post", "get"])
            || low.contains("eval time"),
    }
}

#[component]
pub fn Log() -> impl IntoView {
    view! {
        <h2 class="view-title">"Log"</h2>
        <div class="cols">
            <Events />
            <Output />
        </div>
    }
}

#[component]
fn Events() -> impl IntoView {
    let events = app().pick(|s| s.events.iter().rev().cloned().collect::<Vec<_>>());
    view! {
        <section class="side card" aria-labelledby="h-events">
            <h3 id="h-events">"What the dashboard did"</h3>
            <ol id="events" class="events">
                {move || events.get().into_iter().map(|(time, what)| view! {
                    <li><span class="mono dim">{time}</span><span>{what}</span></li>
                }).collect_view()}
            </ol>
            {move || events.with(Vec::is_empty).then(|| view! {
                <p class="empty">"Nothing yet since the dashboard started. Older entries: logs\\launcher.log"</p>
            })}
        </section>
    }
}

#[component]
fn Output() -> impl IntoView {
    let app = app();
    let f = app.forms;
    let all = app.pick(|s| {
        s.log
            .iter()
            .map(|l| (l.clone(), kind(l)))
            .collect::<Vec<_>>()
    });
    let problems =
        Memo::new(move |_| all.with(|a| a.iter().filter(|l| l.1.bad || l.1.warn).count()));
    // Lines have no number of their own. The same line twice is told apart by counting.
    let rows = Memo::new(move |_| {
        let (filter, search) = (f.log_filter.get(), f.log_search.get().trim().to_lowercase());
        let mut seen: HashMap<String, u32> = HashMap::new();
        all.with(|a| {
            a.iter()
                .filter(|(l, k)| {
                    let on = match filter {
                        "bad" => k.bad || k.warn,
                        "load" => k.load,
                        "req" => k.request,
                        _ => true,
                    };
                    on && l.to_lowercase().contains(&search)
                })
                .map(|(l, k)| {
                    let n = seen.entry(l.clone()).or_default();
                    *n += 1;
                    let look = if k.bad {
                        "l-bad"
                    } else if k.warn {
                        "l-warn"
                    } else {
                        ""
                    };
                    (*n, l.clone(), look)
                })
                .collect::<Vec<_>>()
        })
    });
    let node = NodeRef::<html::Div>::new();
    Effect::new(move |_| {
        rows.track();
        if f.follow.get() {
            // The new lines are in the page a frame later.
            request_animation_frame(move || {
                if let Some(log) = node.get_untracked() {
                    log.set_scroll_top(log.scroll_height());
                }
            });
        }
    });
    let filter = move |name: &'static str, word: &'static str| {
        view! {
            <button type="button" class="tall" data-logf=name aria-pressed=move || (f.log_filter.get() == name).to_string()
                on:click=move |_| f.log_filter.set(name)>
                {word}
                {(name == "bad").then_some(move || Some(problems.get()).filter(|n| *n > 0).map(|n| format!(" {n}")))}
            </button>
        }
    };
    view! {
        <section class="main card pile" aria-labelledby="h-log">
            <div class="row">
                <h3 id="h-log" class="grow">"Server output"</h3>
                <div class="row tight" role="group" aria-label="Show">
                    {filter("all", "Everything")}
                    {filter("bad", "Problems")}
                    {filter("load", "Model loads")}
                    {filter("req", "Requests")}
                </div>
                <button type="button" class="tall" class:primary=move || f.follow.get() data-act="follow"
                    aria-pressed=move || f.follow.get().to_string()
                    on:click=move |_| f.follow.update(|f| *f = !*f)>
                    {move || if f.follow.get() { "Following new lines" } else { "Paused" }}
                </button>
            </div>
            <Search label="Find in the log" name="log-search" placeholder="Type a word, a model name or a task number" value=f.log_search />
            <div id="log" node_ref=node tabindex="0" role="region" aria-labelledby="h-log">
                <For each=move || rows.get() key=|r| r.clone() let:row><div class=row.2>{row.1}</div></For>
                {move || rows.with(Vec::is_empty).then(|| view! {
                    <p class="none dim">{if all.with(Vec::is_empty) { "The server has not written anything yet." } else { "No line matches. Clear the search or pick Everything." }}</p>
                })}
            </div>
            <p id="log-sum" class="tiny dim">
                {move || format!("{} of {} recent lines shown · the full file is logs\\llama-server.log", rows.with(Vec::len), all.with(Vec::len))}
            </p>
        </section>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_sorted_by_what_they_are_about() {
        let k = |s| {
            let k = kind(s);
            (k.bad, k.warn, k.load, k.request)
        };
        assert_eq!(k("ggml_cuda: out of memory"), (true, false, false, false));
        assert_eq!(
            k("srv  load_model: loading model 'a.gguf'"),
            (false, false, true, false)
        );
        assert_eq!(
            k("srv: failed to load model, 'a.gguf'"),
            (true, false, true, false)
        );
        assert_eq!(
            k("slot launch_slot_: id 0 | task 4 | processing task"),
            (false, false, false, true)
        );
        assert_eq!(
            k("srv: no free slot, task 5 is deferred"),
            (false, true, false, true)
        );
        // Part of a word is not the word.
        assert_eq!(k("n_failures_total warned"), (false, false, false, false));
    }
}
