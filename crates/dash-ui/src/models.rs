//! The model list, and beside it the settings of one model with the answer to "does it fit?".
use crate::{app::*, fmt, net, parts::*, top::answer_note, words};
use dash_types::*;
use leptos::{html, prelude::*, task::spawn_local};
use serde_json::{Value, json};
use std::collections::HashMap;
use wasm_bindgen::JsCast;

const EVERY: &str = "*";
const CONTEXTS: [u64; 6] = [4096, 8192, 16384, 32768, 65536, 131072];
const SLOTS: [&str; 7] = ["auto", "1", "2", "3", "4", "6", "8"];

fn in_memory(m: &Model) -> bool {
    matches!(m.status.as_str(), "loaded" | "loading")
}

#[component]
pub fn Models() -> impl IntoView {
    let app = app();
    let f = app.forms;
    let sum = app.pick(|s| {
        let on = s.models.iter().filter(|m| m.status == "loaded").count();
        let mut text = format!("{} in models.ini", s.models.len());
        if s.server.phase == Phase::Running {
            text.push_str(&format!(" · {on} of {} loaded", s.server.models_max));
        }
        text
    });
    let not_running = app
        .pick(|s| (s.server.phase != Phase::Running).then(|| "Start the server first.".to_owned()));
    let none_loaded = app.pick(|s| {
        let any = s.models.iter().any(in_memory);
        (!any).then(|| "No model is loaded.".to_owned())
    });
    let counts = app.pick(|s| {
        let n = |want: fn(&Model) -> bool| s.models.iter().filter(|m| want(m)).count();
        [s.models.len(), n(|m| m.status == "loaded"), n(|m| m.vision)]
    });
    let ids = Memo::new(move |_| {
        let search = f.model_search.get().trim().to_lowercase();
        let filter = f.model_filter.get();
        app.state.with(|s| {
            let all = s.iter().flat_map(|s| &s.models);
            all.filter(|m| match filter {
                "loaded" => m.status == "loaded",
                "vision" => m.vision,
                _ => true,
            })
            .filter(|m| m.id.to_lowercase().contains(&search))
            .map(|m| m.id.clone())
            .collect::<Vec<_>>()
        })
    });
    let filter = move |i: usize, name: &'static str, word: &'static str| {
        view! {
            <button type="button" class="tall" data-filter=name aria-pressed=move || (f.model_filter.get() == name).to_string()
                on:click=move |_| f.model_filter.set(name)>
                {word}" "{move || counts.with(|c| c[i])}
            </button>
        }
    };
    let defaults = app.pick(|s| {
        let ctx = s.defaults.ctx.map_or("context not set".into(), |c| {
            format!("{} context", fmt::count(c))
        });
        let slots = s.defaults.slots.map_or("shared slots".into(), |n| {
            fmt::plural(n as usize, "slot", "slots")
        });
        format!("{ctx} · {slots}")
    });
    let shown = selected(app);
    view! {
        <div class="pile near">
            <div class="row">
                <h2 id="h-models" class="view-title">"Models"</h2>
                <span class="small dim">{move || sum.get()}</span>
                <span class="grow"></span>
                <div class="row tight">
                    <Act act="rescan" place="rescan" label="Rescan folder"
                        title="Add new .gguf files from the models folder to models.ini"
                        run=move |_| app.press("rescan", "/api/models/rescan", json!({}), rescanned) />
                    <Act act="unload-all" place="unload-all" class="danger" label="Unload all"
                        blocked=Signal::derive(move || not_running.get().or_else(|| none_loaded.get()))
                        run=move |_| app.press("unload-all", "/api/models/unload-all", json!({}), answer_note) />
                </div>
            </div>
            <Notes place="rescan" />
            <Notes place="unload-all" />
        </div>
        <div class="cols">
            <section class="main card pile" aria-labelledby="h-models">
                <div class="row low">
                    <Search label="Find a model" name="model-search" placeholder="Type part of a name" value=f.model_search />
                    <div class="row tight" role="group" aria-label="Show">
                        {filter(0, "all", "All")}
                        {filter(1, "loaded", "Loaded")}
                        {filter(2, "vision", "Vision")}
                    </div>
                </div>
                <div class="row card dash defaults" data-id=EVERY>
                    <span class="strong">"Defaults for every model"</span>
                    <span class="mono soft">{move || defaults.get()}</span>
                    <span class="grow"></span>
                    <button type="button" class="sm" data-act="settings-open" data-id=EVERY
                        aria-pressed=move || shown.with(|s| s == EVERY).to_string()
                        on:click=move |_| app.settings(EVERY)>"Edit defaults"</button>
                </div>
                <div class="tbl" hidden=move || ids.with(Vec::is_empty)><table class="fold models">
                    <thead><tr><th>"Model"</th><th class="r">"File size"</th>
                        <th class="r" title="Context per request, in tokens">"Context"</th>
                        <th class="r" title="How many requests the model can serve at once">"Slots"</th>
                        <th class="r" title="Card memory of the running process">"Memory"</th><th>"Status"</th>
                        <th><span class="hidden">"Actions"</span></th></tr></thead>
                    <tbody>
                        <For each=move || ids.get() key=|id| id.clone() let:id><ModelRow id=id shown=shown /></For>
                    </tbody>
                </table></div>
                {move || ids.with(Vec::is_empty).then(|| view! { <p class="empty">
                    {if counts.with(|c| c[0] == 0) { "No models found. Check models_dir in config.json." } else { "No model matches. Clear the search or pick All." }}
                </p> })}
            </section>
            <Panel shown=shown />
        </div>
    }
}

/// The model in the settings panel: the one chosen, or else the first one loaded, or the first.
fn selected(app: App) -> Memo<String> {
    let chosen = app.forms.editing;
    let shown = Memo::new(move |_| {
        let want = chosen.get();
        app.state.with(|s| {
            let models = s.as_ref().map_or(&[][..], |s| &s.models);
            want.filter(|w| w == EVERY || models.iter().any(|m| m.id == *w))
                .or_else(|| {
                    let on = models.iter().find(|m| m.status == "loaded");
                    on.or(models.first()).map(|m| m.id.clone())
                })
                .unwrap_or(EVERY.into())
        })
    });
    // From then on it stays, whatever is loaded or unloaded.
    Effect::new(move |_| {
        let now = shown.get();
        if chosen.with_untracked(|c| c.as_ref() != Some(&now)) {
            chosen.set(Some(now));
        }
    });
    shown
}

fn rescanned(v: &Value) -> Option<String> {
    let added: Vec<&str> = v
        .get("added")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let what = if added.is_empty() {
        "No new model files found.".to_owned()
    } else {
        format!("Added: {}.", added.join(", "))
    };
    Some(
        [Some(what), answer_note(v)]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" "),
    )
}

#[component]
fn ModelRow(id: String, shown: Memo<String>) -> impl IntoView {
    let app = app();
    let m = app.model(&id);
    let running = app.pick(|s| s.server.phase == Phase::Running);
    let slot = StoredValue::new(format!("m:{id}"));
    let saving = format!("set:{id}");
    let id = StoredValue::new(id);
    let mine = Memo::new(move |_| shown.with(|s| id.with_value(|id| s == id)));
    let live = Memo::new(move |_| m.with(in_memory));
    let blocked = Signal::derive(move || {
        let why = m.with(|m| match m.status.as_str() {
            _ if !running.get() => "Start the server first.",
            "unloading" => "The model is still unloading.",
            "loaded" | "loading" => "",
            _ if m.missing => "The model file is missing. Put it back, or press Rescan folder.",
            _ => "",
        });
        (!why.is_empty()).then(|| why.to_owned())
    });
    let badge = Signal::derive(move || {
        if app.is_busy(&saving) {
            ("moving", "Applying".to_owned())
        } else {
            m.with(words::model)
        }
    });
    let memory = move || {
        m.with(|m| {
            let measured = m.memory.as_ref().and_then(|m| m.loaded_mib);
            let own = m.vram_dedicated_mib.or(measured);
            own.filter(|_| m.status == "loaded")
                .map_or("–".into(), fmt::gb)
        })
    };
    let toggle = move |_| {
        let what = if live.get_untracked() {
            "unload"
        } else {
            "load"
        };
        app.press(
            &slot.get_value(),
            &format!("/api/models/{what}"),
            json!({"model": id.get_value()}),
            answer_note,
        );
    };
    view! {
        <tr data-id=id.get_value() data-status=move || m.with(|m| m.status.clone()) class:sel=move || mine.get()>
            <th scope="row">
                {id.get_value()}
                {move || m.with(|m| m.vision).then(|| view! { " "<span class="tag">"vision"</span> })}
            </th>
            <td class="r" data-label="File size">{move || m.with(|m| fmt::file_size(m.size))}</td>
            <td class="r" data-label="Context">{move || m.with(|m| m.ctx.map_or("?".into(), fmt::count))}</td>
            <td class="r" data-label="Slots">{move || m.with(|m| words::slots(m.slots_conf))}</td>
            <td class="r" data-label="Memory">{memory}</td>
            <td data-label="Status"><Status badge=badge /></td>
            <td class="act">
                <div class="row tight end">
                    <button type="button" class="sm" data-act="settings-open" data-id=id.get_value()
                        aria-label=format!("Settings for {}", id.get_value())
                        aria-pressed=move || mine.get().to_string()
                        on:click=move |_| app.settings(&id.get_value())>"Settings"</button>
                    <Act
                        act=Signal::derive(move || if live.get() { "unload" } else { "load" })
                        id=Some(id.get_value())
                        place=slot.get_value()
                        class=Signal::derive(move || if live.get() { "sm lu danger" } else { "sm lu" }.to_owned())
                        label=Signal::derive(move || if live.get() { "Unload" } else { "Load" }.to_owned())
                        about=Signal::derive(move || Some(id.get_value()))
                        blocked=blocked
                        run=toggle
                    />
                </div>
                <Notes place=slot.get_value() />
            </td>
        </tr>
    }
}

/// Whole numbers from the two boxes, or what to type instead. No slots means that four share the context.
fn typed(ctx: &str, slots: &str) -> Result<(u64, Option<u64>), String> {
    let ctx = words::whole(ctx, "Context", 512, 262_144)?;
    let slots = match slots {
        "auto" => None,
        n => Some(words::whole(n, "Slots", 1, 16)?),
    };
    Ok((ctx, slots))
}

#[component]
fn Panel(shown: Memo<String>) -> impl IntoView {
    let app = app();
    let f = app.forms;
    let saved_now = Memo::new(move |_| {
        let id = shown.get();
        app.state.with(|s| {
            let (ctx, slots) = s.as_ref().map_or((None, None), |s| {
                if id == EVERY {
                    return (s.defaults.ctx, s.defaults.slots);
                }
                let m = s.models.iter().find(|m| m.id == id);
                m.map_or((None, None), |m| (m.ctx, m.slots_conf))
            });
            (
                ctx.unwrap_or(8192).to_string(),
                slots.map_or("auto".to_owned(), |n| n.to_string()),
            )
        })
    });
    // What was changed is kept for each model until it is saved or undone.
    let now = Memo::new(move |_| {
        let mine = f.drafts.with(|d| shown.with(|id| d.get(id).cloned()));
        mine.unwrap_or_else(|| saved_now.get())
    });
    let changed = Memo::new(move |_| now.get() != saved_now.get());
    Effect::new(move |_| {
        let id = shown.get();
        if !changed.get() && f.drafts.with_untracked(|d| d.contains_key(&id)) {
            f.drafts.update(|d| {
                d.remove(&id);
            });
        }
    });
    let edit = move |change: &dyn Fn(&mut (String, String))| {
        let mut draft = now.get_untracked();
        change(&mut draft);
        f.drafts.update(|d| {
            d.insert(shown.get_untracked(), draft);
        });
    };
    let ctx = Memo::new(move |_| now.with(|n| n.0.clone()));
    let slots = Memo::new(move |_| now.with(|n| n.1.clone()));
    let state = Memo::new(move |_| {
        let id = shown.get();
        app.state.with(|s| {
            let m = s.iter().flat_map(|s| &s.models).find(|m| m.id == id);
            m.map_or((false, false), |m| (in_memory(m), m.status == "unloading"))
        })
    });
    let slot = Signal::derive(move || format!("set:{}", shown.get()));
    let saving = Memo::new(move |_| slot.with(|s| app.is_busy(s)));
    let input = NodeRef::<html::Input>::new();
    Effect::new(move |_| {
        shown.track();
        if f.just_opened.get()
            && let Some(input) = input.get()
        {
            f.just_opened.set(false);
            // A frame later: the box gets its value after this effect, and that would undo the selection.
            request_animation_frame(move || {
                let _ = input.focus();
                input.select();
            });
        }
    });
    let save = move || {
        let id = shown.get_untracked();
        let place = format!("set:{id}");
        let (ctx, slots) = match now.with_untracked(|n| typed(&n.0, &n.1)) {
            Ok(v) => v,
            Err(e) => return app.note(&place, true, e),
        };
        let sent = slots.map_or(json!("auto"), |n| json!(n));
        app.press(
            &place,
            "/api/models/settings",
            json!({"model": id, "ctx": ctx, "slots": sent}),
            move |v| Some(saved(&id, ctx, slots, v)),
        );
    };
    let blocked = Signal::derive(move || {
        if state.get().1 {
            Some("The model is still unloading.".to_owned())
        } else {
            (!changed.get()).then(|| "These settings are saved already.".to_owned())
        }
    });
    let label = Signal::derive(move || {
        match (saving.get(), changed.get(), state.get().0) {
            (true, _, _) => "Saving…",
            (_, false, _) => "Saved",
            (_, _, true) => "Save and reload",
            _ => "Save",
        }
        .to_owned()
    });
    let math = move || {
        let (c, n) = now.get();
        match typed(&c, &n) {
            Err(e) => e,
            Ok((c, None)) => format!("4 slots share {} tokens", fmt::count(c)),
            Ok((c, Some(n))) => format!(
                "{n} × {} = {} tokens kept in memory",
                fmt::count(c),
                fmt::count(c * n)
            ),
        }
    };
    let choices = {
        let all = std::iter::once((
            "auto".to_owned(),
            "Shared (4 slots, one context)".to_owned(),
        ));
        all.chain((1..=16).map(|n| (n.to_string(), n.to_string())))
            .collect::<Vec<_>>()
    };
    let part_key = Signal::derive(move || format!("model:{}", shown.get()));
    view! {
        <section id="editor" class="side card pile" aria-labelledby="ed-name"
            on:keydown=move |e| {
                // Back to the button of the list, for those who work by keyboard.
                if e.key() == "Escape" {
                    let quoted = json!(shown.get_untracked());
                    let button = document().query_selector(&format!("[data-act=settings-open][data-id={quoted}]")).ok().flatten();
                    if let Some(b) = button.and_then(|b| b.dyn_into::<web_sys::HtmlElement>().ok()) {
                        let _ = b.focus();
                    }
                }
            }>
            <div>
                <p class="tiny dim">"Settings for"</p>
                <h3 id="ed-name" class="any">{move || shown.with(|s| if s == EVERY { "All models (default)".to_owned() } else { s.clone() })}</h3>
            </div>
            <div class="pile near">
                <h4>"Context per request"</h4>
                <p class="small dim">"How much text one request can hold, in tokens."</p>
                <div class="g3" role="group" aria-label="Context per request">
                    {CONTEXTS.map(|c| view! {
                        <button type="button" class="chip" data-ctx=c.to_string()
                            aria-pressed=move || ctx.with(|x| x.trim() == c.to_string()).to_string()
                            on:click=move |_| edit(&|d| d.0 = c.to_string())>{fmt::count(c)}</button>
                    })}
                </div>
                <label class="field"><span>"Or type a size"</span>
                    <input name="ctx" data-field="ctx" type="text" inputmode="numeric" class="number" autocomplete="off" node_ref=input
                        prop:value=move || ctx.get()
                        on:input=move |e| { let v = event_target_value(&e); edit(&|d| d.0 = v.clone()) }
                        on:keydown=move |e| if e.key() == "Enter" && changed.get_untracked() { save() } />
                </label>
            </div>
            <div class="pile near">
                <h4>"Slots"</h4>
                <p class="small dim">"How many requests the model answers at the same time."</p>
                <div class="g4" role="group" aria-label="Slots">
                    {SLOTS.map(|n| view! {
                        <button type="button" class="chip" data-slots=n aria-pressed=move || slots.with(|s| s == n).to_string()
                            on:click=move |_| edit(&|d| d.1 = n.to_owned())>{if n == "auto" { "Shared" } else { n }}</button>
                    })}
                </div>
                <label class="field"><span>"Or choose a number"</span>
                    <select name="slots" data-field="slots" on:change=move |e| { let v = event_target_value(&e); edit(&|d| d.1 = v.clone()) }>
                        {choices.into_iter().map(|(v, words)| {
                            let mine = v.clone();
                            view! { <option value=v prop:selected=move || slots.with(|s| *s == mine)>{words}</option> }
                        }).collect_view()}
                    </select>
                </label>
            </div>
            <div class="inset">
                <p class="mono">{math}</p>
                <LiveFit shown=shown now=now />
            </div>
            <div class="row">
                <Act act="settings-save" id=Signal::derive(move || Some(shown.get())) place=slot class="primary act44"
                    label=label blocked=blocked run=move |_| save() />
                <Act act="settings-reset" id=Signal::derive(move || Some(shown.get())) place=slot class="act44" label="Undo changes"
                    blocked=Signal::derive(move || (!changed.get()).then(|| "Nothing was changed.".to_owned()))
                    run=move |_| f.drafts.update(|d| { d.remove(&shown.get_untracked()); }) />
            </div>
            <Notes place=slot />
            <p class="tiny dim">
                "Saved to models.ini."
                {move || (changed.get() && state.get().0).then_some(" Saving reloads this model.")}
            </p>
            <Show when=move || shown.with(|s| s != EVERY)>
                <details class="plain">
                    <summary>"What the memory is made of"</summary>
                    <div class="pile near">
                        <div class="row">
                            <Act act="fit" id=Signal::derive(move || Some(shown.get())) place=part_key class="sm" label="Will it fit?"
                                title="Estimate the parts of the memory these settings need. Loads nothing."
                                run=move |_| match now.with_untracked(|n| typed(&n.0, &n.1)) {
                                    Ok((ctx, slots)) => fit(app, &part_key.get_untracked(), json!({"model": shown.get_untracked(), "ctx": ctx, "slots": slots})),
                                    Err(e) => app.note(&part_key.get_untracked(), true, e),
                                } />
                        </div>
                        <FitAnswer key=part_key />
                    </div>
                </details>
            </Show>
        </section>
    }
}

/// What a model needs with the settings in the panel, and by whose word.
#[derive(Clone, PartialEq)]
struct Need {
    mib: f64,
    measured: bool,
    margin: f64,
    /// Used by programs that are not our models, where the estimate told it.
    strangers: Option<f64>,
}

/// Whether the changed settings fit beside what is on the card now, before anything is saved.
#[component]
fn LiveFit(shown: Memo<String>, now: Memo<(String, String)>) -> impl IntoView {
    let app = app();
    let ask = Memo::new(move |_| {
        let (ctx, slots) = now.with(|n| typed(&n.0, &n.1)).ok()?;
        Some((shown.get(), ctx, slots)).filter(|a| a.0 != EVERY)
    });
    let measured = Memo::new(move |_| {
        let (id, ctx, slots) = ask.get()?;
        app.state.with(|s| {
            let m = s.as_ref()?.models.iter().find(|m| m.id == id)?;
            let k = m.memory.as_ref()?;
            // Slots that share the context add nothing to it.
            Some(k.fixed_mib? + k.mib_per_token? * (ctx * slots.unwrap_or(1)) as f64)
        })
    });
    let answer = RwSignal::new(None::<Result<Fit, String>>);
    let latest = StoredValue::new(0_u64);
    let need_answer = Memo::new(move |_| ask.get().filter(|_| measured.with(Option::is_none)));
    Effect::new(move |_| {
        let want = need_answer.get();
        latest.update_value(|n| *n += 1);
        let mine = latest.get_value();
        answer.set(None);
        let Some((id, ctx, slots)) = want else { return };
        spawn_local(async move {
            // Only once the typing pauses. The estimate starts a program each time.
            sleep(400).await;
            if latest.try_get_value() != Some(mine) {
                return;
            }
            let mut body = json!({"model": id, "ctx": ctx});
            if let Some(n) = slots {
                body["slots"] = json!(n);
            }
            // One estimate runs at a time. Another button or window may have pushed this one out: then it asks again.
            for _ in 0..10 {
                let got = net::post("/api/fit", &body).await.and_then(|v| {
                    serde_json::from_value::<Fit>(v)
                        .map_err(|e| format!("The estimate could not be read ({e})."))
                });
                if latest.try_get_value() != Some(mine) {
                    return;
                }
                let pushed_out = got.as_ref().is_ok_and(|f| {
                    f.error
                        .as_ref()
                        .is_some_and(|e| e.starts_with("A newer estimate"))
                });
                if !pushed_out {
                    answer.try_set(Some(got));
                    return;
                }
                sleep(1000).await;
            }
        });
    });
    // The card, and what this model holds of it now. A process whose memory is not known leaves the rest unknown too.
    let card = Memo::new(move |_| {
        let id = shown.get();
        app.state.with(|s| {
            let s = s.as_ref()?;
            let (used, total) = s
                .gpu
                .iter()
                .flatten()
                .find_map(|g| g.used_mib.zip(g.total_mib))?;
            let m = s.models.iter().find(|m| m.id == id)?;
            let own = m
                .vram_dedicated_mib
                .or(m.memory.as_ref().and_then(|k| k.loaded_mib));
            let mine = if in_memory(m) || m.status == "unloading" {
                own
            } else {
                Some(0.0)
            };
            // A tenth of a GB is as fine as it is shown; less would redraw the bar each second.
            Some((
                mine.map(|v| ((used - v).max(0.0) / 25.0).round() * 25.0),
                total,
            ))
        })
    });
    let quiet = |text: String| {
        view! { <p class="small dim" id="live-fit" data-verdict="unknown">{text}</p> }.into_any()
    };
    move || {
        if shown.with(|s| s == EVERY) {
            return quiet("Applies to every model without its own setting.".into());
        }
        if ask.with(Option::is_none) {
            return quiet("The fit is shown once both are whole numbers.".into());
        }
        let need = match (measured.get(), answer.get()) {
            (Some(mib), _) => Need { mib, measured: true, margin: 512.0, strangers: None },
            (_, None) => return view! { <p class="small dim" data-verdict="pending" role="status">"Working out whether it fits…"</p> }.into_any(),
            (_, Some(Err(e))) => return quiet(format!("Whether it fits is not known. {e}")),
            (_, Some(Ok(f))) if f.verdict == "unknown" || f.total_mib <= 0.0 => {
                let why = f.error.or(f.models.into_iter().find_map(|m| m.error)).unwrap_or(f.text);
                return quiet(format!("Whether it fits is not known. {why}"));
            }
            (_, Some(Ok(f))) => Need { mib: f.total_mib, measured: false, margin: f.margin_mib, strangers: f.other_used_mib },
        };
        let Some((other, total)) = card.get() else {
            return quiet(format!(
                "It needs about {}. The graphics memory figures are not available, so the fit cannot be checked.",
                fmt::gb(need.mib)
            ));
        };
        let Some(other) = other.or(need.strangers) else {
            return quiet(format!(
                "It needs about {}. What the others on the card use is not known.",
                fmt::gb(need.mib)
            ));
        };
        fit_bar(&need, other, total).into_any()
    }
}

fn fit_bar(need: &Need, other: f64, total: f64) -> impl IntoView + use<> {
    let free = (total - other).max(0.0);
    let left = free - need.mib;
    let (verdict, mark, look, text) = if left < 0.0 {
        let alone = need.strangers.is_some_and(|s| total - s >= need.mib);
        let or = if alone {
            "Unload another model first; then it fits."
        } else {
            "What does not fit goes to system memory, which is slow."
        };
        (
            "spills",
            "✕",
            "bad",
            format!(
                "Does not fit: about {} short beside what is on the card now. {or}",
                fmt::gb(-left)
            ),
        )
    } else if left < need.margin {
        (
            "tight",
            "!",
            "read",
            format!("Fits, but leaves only {} free.", fmt::mem(left)),
        )
    } else {
        (
            "fits",
            "✓",
            "good",
            format!("Fits, with {} to spare.", fmt::gb(left)),
        )
    };
    let colour = if left < 0.0 { "f-bad" } else { "f-soft" };
    let (o, n, t) = (fmt::gb(other), fmt::gb(need.mib), fmt::gb(total));
    view! {
        <div class="pile near" id="live-fit" data-verdict=verdict role="status">
            {bar(
                vec![(share(other, total), "f-mute"), (share(need.mib.min(free), total), colour)],
                format!("Others use {o}, this model needs {n} of {t}"),
            )}
            <div class="legend">
                {swatch("f-mute", format!("Others in use {o}"))}
                {swatch(colour, format!("This model about {n}"))}
                <span>{t}" card"</span>
            </div>
            <p class="small"><b class=look aria-hidden="true">{mark}</b>" "{text}</p>
            <p class="tiny dim">{if need.measured {
                "Worked out from what the server measured for this model."
            } else {
                "Our own estimate, from the model file. The server gave no measurement."
            }}</p>
        </div>
    }
}

fn saved(id: &str, ctx: u64, slots: Option<u64>, v: &Value) -> String {
    let what = if id == "*" { "Defaults" } else { id };
    let slots = match slots {
        None => "shared slots".to_owned(),
        Some(n) => fmt::plural(n as usize, "slot", "slots"),
    };
    let mut out = vec![format!(
        "{what}: context {} per request, {slots}.",
        fmt::count(ctx)
    )];
    let reloaded: Vec<&str> = v
        .get("reloaded")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if !reloaded.is_empty() {
        out.push(format!("Reloaded {}.", reloaded.join(", ")));
    } else if v.get("applied") == Some(&Value::Bool(false)) {
        out.push("Used the next time the server starts.".into());
    }
    out.extend(answer_note(v));
    out.join(" ")
}

/// Asks for an estimate and keeps it under `key`, which is also the button's slot.
pub fn fit(app: App, key: &str, mut body: Value) {
    if let Some(map) = body.as_object_mut() {
        map.retain(|_, v| !v.is_null());
    }
    let keep = key.to_owned();
    app.fits.update(|f: &mut HashMap<String, Fit>| {
        f.remove(key);
    });
    app.press(
        key,
        "/api/fit",
        body,
        move |v| match serde_json::from_value::<Fit>(v.clone()) {
            Ok(fit) => {
                app.fits.update(|f| {
                    f.insert(keep, fit);
                });
                None
            }
            Err(e) => Some(format!(
                "The estimate could not be read ({e}). Reload the page."
            )),
        },
    );
}

#[component]
pub fn FitAnswer(#[prop(into)] key: Signal<String>) -> impl IntoView {
    let app = app();
    let fit = Memo::new(move |_| key.with(|k| app.fits.with(|f| f.get(k).cloned())));
    view! {
        <Notes place=key />
        {move || fit.get().map(|f| {
            let (look, verdict) = match f.verdict.as_str() {
                "fits" => ("good", "Fits"),
                "tight" => ("read", "Tight"),
                "spills" => ("bad", "Does not fit"),
                _ => ("off", "Cannot tell"),
            };
            let card = f.card_mib.map_or("unknown".into(), fmt::mem);
            let other = f.other_used_mib.map_or("unknown".into(), fmt::mem);
            view! {
                <div class="answer pile near" data-verdict=f.verdict.clone() role="status">
                    <p class="verdict" data-verdict=f.verdict.clone()><b class=look>{verdict}": "</b>{f.text.clone()}</p>
                    <div class="tbl"><table class="fold">
                        <thead><tr><th>"Model"</th><th class="r">"Weights"</th><th class="r">"Context"</th>
                            <th class="r">"Working space"</th><th class="r">"Total"</th></tr></thead>
                        <tbody>
                            {f.models.iter().map(|m| view! {
                                <tr>
                                    <th scope="row">{m.id.clone()}{m.error.clone().map(|e| view! { <span class="under"><b class="bad">{e}</b></span> })}</th>
                                    <td class="r" data-label="Weights">{fmt::mem(m.model_mib)}</td>
                                    <td class="r" data-label="Context">{fmt::mem(m.context_mib)}</td>
                                    <td class="r" data-label="Working space">{fmt::mem(m.compute_mib)}</td>
                                    <td class="r" data-label="Total">{fmt::mem(m.total_mib)}</td>
                                </tr>
                            }).collect_view()}
                        </tbody>
                    </table></div>
                    <p class="small dim">
                        {format!("Needs {} of {card}. Other programs use {other}. Kept free: {}.", fmt::mem(f.total_mib), fmt::mem(f.margin_mib))}
                    </p>
                </div>
            }
        })}
    }
}
