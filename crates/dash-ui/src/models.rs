//! The model table, with the settings form that opens inside it.
use crate::{app::*, fmt, parts::*, top::answer_note, words};
use dash_types::*;
use leptos::{html, prelude::*};
use serde_json::{Value, json};
use std::collections::HashMap;
use wasm_bindgen::JsCast;

/// `full` adds the buttons that load and unload.
#[component]
pub fn Models(full: bool) -> impl IntoView {
    let app = app();
    let ids = app.pick(|s| s.models.iter().map(|m| m.id.clone()).collect::<Vec<_>>());
    let ready = app.pick(|s| s.ready);
    let not_running = app
        .pick(|s| (s.server.phase != Phase::Running).then(|| "Start the server first.".to_owned()));
    let none_loaded = app.pick(|s| {
        let any = s
            .models
            .iter()
            .any(|m| matches!(m.status.as_str(), "loaded" | "loading"));
        (!any).then(|| "No model is loaded.".to_owned())
    });
    view! {
        <section aria-labelledby="h-models">
            <div class="head">
                <h2 id="h-models">{if full { "Models" } else { "Model settings" }}</h2>
                {full
                    .then(|| {
                        view! {
                            <div class="row">
                                <Act act="rescan" place="rescan" label="Rescan folder"
                                    title="Add new .gguf files from the models folder to models.ini"
                                    run=move |_| app.press("rescan", "/api/models/rescan", json!({}), rescanned) />
                                <Act act="unload-all" place="unload-all" class="danger" label="Unload all"
                                    blocked=Signal::derive(move || not_running.get().or_else(|| none_loaded.get()))
                                    run=move |_| app.press("unload-all", "/api/models/unload-all", json!({}), answer_note) />
                            </div>
                        }
                    })}
            </div>
            <Notes place="rescan" />
            <Notes place="unload-all" />
            <table class="stack models">
                <thead>
                    <tr>
                        <th>"Model"</th>
                        <th class="num">"Size"</th>
                        <th class="num" title="Context per request, in tokens">"Context"</th>
                        <th class="num" title="How many requests the model can serve at once">"Slots"</th>
                        <th>"Status"</th>
                        <th><span class="hidden">"Actions"</span></th>
                    </tr>
                </thead>
                <tbody>
                    <DefaultRow />
                    <Editor id="*".to_owned() />
                    <For each=move || ids.get() key=|id| id.clone() let:id>
                        <ModelRow id=id.clone() full=full />
                        <Editor id=id />
                    </For>
                </tbody>
            </table>
            {move || {
                (ready.get() && ids.with(Vec::is_empty))
                    .then(|| view! { <p class="dim">"No models found. Check models_dir in config.json."</p> })
            }}
            <datalist id="ctx-choices">
                {["2048", "4096", "8192", "16384", "32768", "65536", "131072"].map(|v| view! { <option value=v></option> })}
            </datalist>
        </section>
    }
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
fn DefaultRow() -> impl IntoView {
    let d = app().pick(|s| s.defaults.clone());
    view! {
        <tr data-id="*">
            <td class="name">"All models (default)"</td>
            <td class="num" data-label="Size"></td>
            <td class="num" data-label="Context">{move || d.with(|d| d.ctx.map_or("?".into(), fmt::count))}</td>
            <td class="num" data-label="Slots">{move || d.with(|d| words::slots(d.slots))}</td>
            <td></td>
            <td class="act">
                <SettingsButton id="*".to_owned() />
                <SavedNote id="*".to_owned() />
            </td>
        </tr>
    }
}

#[component]
fn ModelRow(id: String, full: bool) -> impl IntoView {
    let app = app();
    let find = id.clone();
    let m = app.pick(move |s| {
        s.models
            .iter()
            .find(|m| m.id == find)
            .cloned()
            .unwrap_or_default()
    });
    let running = app.pick(|s| s.server.phase == Phase::Running);
    let slot = StoredValue::new(format!("m:{id}"));
    let id = StoredValue::new(id);
    let live = Memo::new(move |_| m.with(|m| matches!(m.status.as_str(), "loaded" | "loading")));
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
    // "idle" says too little in a list of files: it has to say that the model is in memory.
    let badge = Signal::derive(move || {
        let (look, word) = m.with(words::model);
        if word == "idle" {
            ("good", "loaded, idle".to_owned())
        } else {
            (look, word)
        }
    });
    let toggle = move |_| {
        let what = if live.get_untracked() {
            "/api/models/unload"
        } else {
            "/api/models/load"
        };
        app.press(
            &slot.get_value(),
            what,
            json!({"model": id.get_value()}),
            answer_note,
        );
    };
    view! {
        <tr data-id=id.get_value() data-status=move || m.with(|m| m.status.clone())>
            <td class="name">
                {id.get_value()}
                {move || m.with(|m| m.vision).then(|| view! { <span class="tag">"vision"</span> })}
            </td>
            <td class="num" data-label="Size">{move || m.with(|m| fmt::file_size(m.size))}</td>
            <td class="num" data-label="Context">{move || m.with(|m| m.ctx.map_or("?".into(), fmt::count))}</td>
            <td class="num" data-label="Slots">{move || m.with(|m| words::slots(m.slots_conf))}</td>
            <td data-label="Status"><Pill badge=badge /></td>
            <td class="act">
                <div class="row end">
                    <SettingsButton id=id.get_value() />
                    {full
                        .then(|| {
                            view! {
                                <Act
                                    act=Signal::derive(move || if live.get() { "unload" } else { "load" })
                                    id=Some(id.get_value())
                                    place=slot.get_value()
                                    label=Signal::derive(move || if live.get() { "Unload" } else { "Load" }.to_owned())
                                    about=Signal::derive(move || Some(id.get_value()))
                                    blocked=blocked
                                    run=toggle
                                />
                            }
                        })}
                </div>
                <Notes place=slot.get_value() />
                <SavedNote id=id.get_value() />
            </td>
        </tr>
    }
}

#[component]
fn SettingsButton(id: String) -> impl IntoView {
    let app = app();
    let f = app.forms;
    let find = id.clone();
    let conf = app.pick(move |s| match find.as_str() {
        "*" => s.defaults.clone(),
        id => s
            .models
            .iter()
            .find(|m| m.id == id)
            .map_or(ModelSettings::default(), |m| ModelSettings {
                ctx: m.ctx,
                slots: m.slots_conf,
            }),
    });
    let mine = id.clone();
    let open = Memo::new(move |_| f.editing.with(|e| e.as_deref() == Some(mine.as_str())));
    let about = if id == "*" {
        "for all models".to_owned()
    } else {
        format!("for {id}")
    };
    let slot = format!("set:{id}");
    let toggle_id = id.clone();
    view! {
        <Act
            act="settings-open"
            id=Some(id)
            place=slot
            label="Settings"
            title="Set context size and slots"
            about=Some(about)
            run=move |_| {
                if open.get_untracked() {
                    f.editing.set(None);
                    return;
                }
                let now = conf.get_untracked();
                f.ctx.set(now.ctx.unwrap_or(8192).to_string());
                f.slots.set(words::slots(now.slots));
                f.just_opened.set(true);
                f.editing.set(Some(toggle_id.clone()));
            }
        />
    }
}

/// The answer to Save, once the form that held the button has closed.
#[component]
fn SavedNote(id: String) -> impl IntoView {
    let f = app().forms;
    let slot = StoredValue::new(format!("set:{id}"));
    let closed = Memo::new(move |_| f.editing.with(|e| e.as_deref() != Some(id.as_str())));
    move || {
        closed
            .get()
            .then(|| view! { <Notes place=slot.get_value() /> })
    }
}

/// The row under a model that holds its form. Values are read from the server once, when it opens.
#[component]
fn Editor(id: String) -> impl IntoView {
    let f = app().forms;
    let mine = id.clone();
    let open = Memo::new(move |_| f.editing.with(|e| e.as_deref() == Some(mine.as_str())));
    move || open.get().then(|| view! { <EditorForm id=id.clone() /> })
}

#[component]
fn EditorForm(id: String) -> impl IntoView {
    let app = app();
    let f = app.forms;
    let find = id.clone();
    let loaded = app.pick(move |s| {
        s.models
            .iter()
            .any(|m| m.id == find && matches!(m.status.as_str(), "loaded" | "loading"))
    });
    let slot = StoredValue::new(format!("set:{id}"));
    let fit_key = StoredValue::new(format!("model:{id}"));
    let id = StoredValue::new(id);
    let every = id.with_value(|i| i == "*");
    let first = NodeRef::<html::Input>::new();
    Effect::new(move |_| {
        if let Some(input) = first.get()
            && f.just_opened.get_untracked()
        {
            f.just_opened.set(false);
            // A frame later: the box gets its value after this effect, and that would undo the selection.
            request_animation_frame(move || {
                let _ = input.focus();
                input.select();
            });
        }
    });
    let close = move || {
        f.editing.set(None);
        // Back to the button that opened it, or keyboard users start again at the top of the page.
        let quoted = json!(id.get_value());
        let button = document()
            .query_selector(&format!("[data-act=settings-open][data-id={quoted}]"))
            .ok()
            .flatten();
        if let Some(b) = button.and_then(|b| b.dyn_into::<web_sys::HtmlElement>().ok()) {
            let _ = b.focus();
        }
    };
    let typed = move || -> Result<(u64, Option<u64>), String> {
        let ctx = words::whole(&f.ctx.get_untracked(), "Context", 512, 262_144)?;
        let slots = f.slots.get_untracked();
        Ok((
            ctx,
            if slots == "auto" {
                None
            } else {
                Some(words::whole(&slots, "Slots", 1, 16)?)
            },
        ))
    };
    let save = move || {
        let (ctx, slots) = match typed() {
            Ok(v) => v,
            Err(e) => return app.note(&slot.get_value(), true, e),
        };
        let sent = slots.map_or(json!("auto"), |n| json!(n));
        app.press(
            &slot.get_value(),
            "/api/models/settings",
            json!({"model": id.get_value(), "ctx": ctx, "slots": sent}),
            move |v| {
                // Closed only if this form is still the open one: the save may have taken minutes.
                if f.editing
                    .with_untracked(|e| e.as_ref() == Some(&id.get_value()))
                {
                    close();
                }
                Some(saved(&id.get_value(), ctx, slots, v))
            },
        );
    };
    let hint = move || {
        let Ok(ctx) = f.ctx.get().trim().parse::<u64>() else {
            return String::new();
        };
        let mut out = match f.slots.get().parse::<u64>() {
            Ok(n) => format!(
                "{n} × {} = {} tokens of memory.",
                fmt::count(ctx),
                fmt::count(ctx.saturating_mul(n))
            ),
            Err(_) => format!("4 slots sharing {} tokens.", fmt::count(ctx)),
        };
        if every {
            out.push_str(" Applies to models without their own setting.");
        }
        if loaded.get() {
            out.push_str(" Saving reloads this model.");
        }
        out
    };
    let saving = Memo::new(move |_| slot.with_value(|s| app.is_busy(s)));
    let slot_choices = Signal::derive(move || {
        let mut all: Vec<String> = vec!["auto".to_owned()];
        all.extend((1..=16).map(|n: u32| n.to_string()));
        let now = f.slots.get();
        if !now.is_empty() && !all.contains(&now) {
            all.push(now);
        }
        all.into_iter()
            .map(|v| {
                (
                    v.clone(),
                    if v == "auto" {
                        "auto (4, shared)".to_owned()
                    } else {
                        v
                    },
                )
            })
            .collect()
    });
    view! {
        <tr class="editor">
            <td colspan="6">
                <form
                    class="edit"
                    aria-label=format!("Settings for {}", if every { "all models".to_owned() } else { id.get_value() })
                    on:submit=move |e| {
                        e.prevent_default();
                        save();
                    }
                    on:keydown=move |e| {
                        if e.key() == "Escape" {
                            close();
                        }
                    }
                >
                    <label>
                        <span>"Context per request"</span>
                        <input name="ctx" data-field="ctx" type="text" inputmode="numeric" class="number" list="ctx-choices" autocomplete="off"
                            node_ref=first
                            prop:value=move || f.ctx.get()
                            on:input=move |e| f.ctx.set(event_target_value(&e)) />
                    </label>
                    <Choice label="Slots" name="slots" value=f.slots options=slot_choices />
                    <div class="row">
                        <Act act="settings-save" id=Some(id.get_value()) place=slot.get_value() class="primary"
                            label=Signal::derive(move || if saving.get() { "Saving…" } else { "Save" }.to_owned())
                            run=move |_| save() />
                        {(!every)
                            .then(|| view! {
                                <Act act="fit" id=Some(id.get_value()) place=fit_key.get_value() label="Will it fit?"
                                    title="Estimate the memory these settings need. Loads nothing."
                                    run=move |_| match typed() {
                                        Ok((ctx, slots)) => fit(app, &fit_key.get_value(), json!({"model": id.get_value(), "ctx": ctx, "slots": slots})),
                                        Err(e) => app.note(&fit_key.get_value(), true, e),
                                    } />
                            })}
                        <button type="button" data-act="settings-close" on:click=move |_| close()>"Close"</button>
                    </div>
                    <span class="dim hint">{hint}</span>
                </form>
                <Notes place=slot.get_value() />
                <FitAnswer key=fit_key.get_value() />
            </td>
        </tr>
    }
}

fn saved(id: &str, ctx: u64, slots: Option<u64>, v: &Value) -> String {
    let what = if id == "*" { "Defaults" } else { id };
    let slots = match slots {
        None => "auto slots".to_owned(),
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
                <div class="answer" data-verdict=f.verdict.clone() role="status">
                    <p><b class=format!("say {look}")>{verdict}</b>" "{f.text.clone()}</p>
                    <table class="stack">
                        <thead><tr><th>"Model"</th><th class="num">"Weights"</th><th class="num">"Context"</th>
                            <th class="num">"Working space"</th><th class="num">"Total"</th></tr></thead>
                        <tbody>
                            {f.models.iter().map(|m| view! {
                                <tr>
                                    <td class="name">{m.id.clone()}{m.error.clone().map(|e| view! { <span class="say bad">" "{e}</span> })}</td>
                                    <td class="num" data-label="Weights">{fmt::mem(m.model_mib)}</td>
                                    <td class="num" data-label="Context">{fmt::mem(m.context_mib)}</td>
                                    <td class="num" data-label="Working space">{fmt::mem(m.compute_mib)}</td>
                                    <td class="num" data-label="Total">{fmt::mem(m.total_mib)}</td>
                                </tr>
                            }).collect_view()}
                        </tbody>
                    </table>
                    <p class="dim">
                        {format!("Needs {} of {card}. Other programs use {other}. Kept free: {}.", fmt::mem(f.total_mib), fmt::mem(f.margin_mib))}
                    </p>
                </div>
            }
        })}
    }
}
