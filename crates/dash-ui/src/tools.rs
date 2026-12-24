//! Will it fit, how sure is it, what is faster. Each says what it does before it does it.
use crate::{
    app::*,
    fmt,
    models::{FitAnswer, fit, forget_fit},
    parts::*,
    words,
};
use dash_types::*;
use leptos::prelude::*;
use serde_json::{Value, json};

#[component]
pub fn Tools() -> impl IntoView {
    view! {
        <h2 class="view-title">"Tools"</h2>
        <Subject />
        <FitTool />
        <ProbeTool />
        <BenchTool />
    }
}

/// An empty box means "as it is set now".
fn optional(text: &str, what: &str, low: u64, high: u64) -> Result<Option<u64>, String> {
    if text.trim().is_empty() {
        Ok(None)
    } else {
        words::whole(text, what, low, high).map(Some)
    }
}

/// The profile called `project/name`.
fn profile_of<'a>(s: &'a State, key: &str) -> Option<&'a Profile> {
    let (project, name) = key.split_once('/')?;
    let project = s.projects.iter().find(|p| p.id == project)?;
    project.profiles.iter().find(|p| p.name == name)
}

/// One model and one profile for all the tools below, so that a choice is made once.
#[component]
fn Subject() -> impl IntoView {
    let app = app();
    let f = app.forms;
    // Every model is listed, or a reload would change the choice while a prompt is being typed.
    let models = app.pick(|s| {
        let mut all: Vec<_> = s
            .models
            .iter()
            .map(|m| (m.status != "loaded", m.id.clone()))
            .collect();
        all.sort();
        all.into_iter()
            .map(|(out, id)| {
                let words = if out {
                    format!("{id} (not loaded)")
                } else {
                    id.clone()
                };
                (id, words)
            })
            .collect::<Vec<_>>()
    });
    let profiles = app.pick(|s| {
        let mut all: Vec<_> = s
            .projects
            .iter()
            .flat_map(|p| p.profiles.iter().map(|f| format!("{}/{}", p.id, f.name)))
            .collect();
        // The profile in use comes first: it is the one most likely to be tested.
        let on = words::active(s);
        all.sort_by_key(|key| on.as_ref() != Some(key));
        all.into_iter().map(|k| (k.clone(), k)).collect::<Vec<_>>()
    });
    // Choosing a profile brings one of its models with it. Coming back to this view changes nothing.
    Effect::new(move |before: Option<String>| {
        let key = f.tool_profile.get();
        if before.is_some_and(|b| b != key) {
            let ids = app.state.with_untracked(|s| {
                let profile = s.as_ref().and_then(|s| profile_of(s, &key));
                profile.map_or(vec![], |p| {
                    p.models.iter().map(|m| m.id.clone()).collect::<Vec<_>>()
                })
            });
            if let Some(first) = ids.first()
                && !ids.contains(&f.tool_model.get_untracked())
            {
                f.tool_model.set(first.clone());
            }
        }
        key
    });
    view! {
        <section class="card pile" aria-labelledby="h-subject">
            <h3 id="h-subject">"What to test"</h3>
            <div class="row low">
                <Choice label="Model" name="model" value=f.tool_model options=models />
                <Choice label="Profile" name="profile" value=f.tool_profile options=profiles />
            </div>
        </section>
    }
}

#[component]
fn FitTool() -> impl IntoView {
    let app = app();
    let f = app.forms;
    let model = Signal::derive(move || Some(f.tool_model.get()).filter(|m| !m.is_empty()));
    let profile = Signal::derive(move || Some(f.tool_profile.get()).filter(|p| !p.is_empty()));
    let missing = |chosen: Signal<Option<String>>, what: &'static str| {
        let there = app.pick(move |s| {
            chosen.with(|c| {
                c.as_ref().is_none_or(|c| match what {
                    "model" => s.models.iter().any(|m| m.id == *c),
                    _ => profile_of(s, c).is_some(),
                })
            })
        });
        Signal::derive(move || match chosen.get() {
            None => Some(format!("There is no {what} to choose yet.")),
            Some(c) => (!there.get()).then(|| words::gone(&c)),
        })
    };
    Effect::new(move |before: Option<[String; 4]>| {
        let is = [f.tool_model, f.tool_profile, f.fit_ctx, f.fit_slots].map(|s| s.get());
        if before.is_some_and(|b| b != is) {
            forget_fit(app, "tool-fit");
        }
        is
    });
    let run_model = move |_| {
        let body = optional(&f.fit_ctx.get_untracked(), "Context", 512, 262_144).and_then(|ctx| {
            let slots = optional(&f.fit_slots.get_untracked(), "Slots", 1, 16)?;
            Ok(json!({"model": f.tool_model.get_untracked(), "ctx": ctx, "slots": slots}))
        });
        match body {
            Ok(body) => fit(app, "tool-fit", body),
            Err(e) => app.note("tool-fit", true, e),
        }
    };
    view! {
        <section class="card pile" aria-labelledby="h-fit">
            <h3 id="h-fit">"Will it fit?"</h3>
            <p class="small dim">"Estimates the card memory a model or a profile needs. Loads nothing."</p>
            <div class="row low">
                <Field label="Context per request" name="fit-ctx" value=f.fit_ctx number=true placeholder="as set" />
                <Field label="Slots" name="fit-slots" value=f.fit_slots number=true placeholder="as set" />
                <Act act="fit" id=model place="tool-fit" class="primary" label="Will the model fit?"
                    blocked=missing(model, "model") run=run_model />
                <Act act="fit" id=profile place="tool-fit" label="Will the profile fit?"
                    title="Uses the profile's own context and slots"
                    blocked=missing(profile, "profile")
                    run=move |_| fit(app, "tool-fit", json!({"profile": f.tool_profile.get_untracked()})) />
            </div>
            <FitAnswer key="tool-fit" />
        </section>
    }
}

#[component]
fn ProbeTool() -> impl IntoView {
    let app = app();
    let f = app.forms;
    let blocked = Memo::new(move |_| {
        let id = f.tool_model.get();
        let loaded = app.state.with(|s| {
            s.as_ref()
                .is_some_and(|s| s.models.iter().any(|m| m.id == id && m.status == "loaded"))
        });
        (!loaded).then(|| "This model is not loaded. Load it first, or choose another.".to_owned())
    });
    let run = move |_| {
        let prompt = f.probe_prompt.get_untracked();
        let numbers = words::whole(&f.probe_n.get_untracked(), "Tokens to write", 1, 2048)
            .and_then(|n| {
                Ok((
                    n,
                    words::whole(&f.probe_top.get_untracked(), "Candidates", 1, 100)?,
                ))
            });
        let (n, top) = match numbers {
            _ if prompt.trim().is_empty() => {
                return app.note("probe", true, "Write a prompt first.");
            }
            Ok(n) => n,
            Err(e) => return app.note("probe", true, e),
        };
        app.probe.set(None);
        let body = json!({"model": f.tool_model.get_untracked(), "prompt": prompt, "n_predict": n, "top": top});
        app.press(
            "probe",
            "/api/probe",
            body,
            move |v| match serde_json::from_value::<Probe>(v.clone()) {
                Ok(p) => {
                    app.probe.set(Some(p));
                    None
                }
                Err(e) => Some(format!(
                    "The answer could not be read ({e}). Reload the page."
                )),
            },
        );
    };
    let busy = Memo::new(move |_| app.is_busy("probe"));
    view! {
        <section class="card pile" aria-labelledby="h-probe">
            <h3 id="h-probe">"Probe"</h3>
            <p class="small dim">"Continues one prompt and shows how sure the model was of each token. Uses a loaded model, and never loads one."</p>
            <div class="row low">
                <Field label="Tokens to write" name="probe-n" value=f.probe_n number=true />
                <Field label="Candidates per token" name="probe-top" value=f.probe_top number=true />
            </div>
            <label class="field"><span>"Prompt"</span>
                <textarea name="prompt" data-field="prompt" rows="4" prop:value=move || f.probe_prompt.get()
                    on:input=move |e| f.probe_prompt.set(event_target_value(&e))></textarea></label>
            <div class="row">
                <Act act="probe" place="probe" class="primary" blocked=Signal::derive(move || blocked.get())
                    label=Signal::derive(move || if busy.get() { "Writing…" } else { "Probe" }.to_owned()) run=run />
            </div>
            <Notes place="probe" />
            {move || app.probe.get().map(probe_answer)}
        </section>
    }
}

/// Spaces and line ends are tokens too, and have to be seen.
fn visible(t: &str) -> String {
    t.replace('\n', "↵").replace('\t', "⇥")
}

fn probe_answer(p: Probe) -> impl IntoView {
    let tokens = p
        .tokens
        .iter()
        .map(|t| {
            let doubt = match t.entropy {
                e if e < 0.5 => "d0",
                e if e < 1.5 => "d1",
                e if e < 2.5 => "d2",
                _ => "d3",
            };
            let title = format!(
                "{} likely, {} bits of doubt",
                fmt::percent(t.p),
                fmt::short(t.entropy)
            );
            view! { <span class=doubt title=title>{t.text.clone()}</span> }
        })
        .collect_view();
    let rows = p
        .tokens
        .into_iter()
        .enumerate()
        .map(|(i, t)| {
            let others = t
                .alternatives
                .iter()
                .map(|a| format!("“{}” {}", visible(&a.text), fmt::percent(a.p)))
                .collect::<Vec<_>>()
                .join(", ");
            view! {
                <tr>
                    <td class="r" data-label="No.">{i + 1}</td>
                    <td class="mono" data-label="Token">"“"{visible(&t.text)}"”"</td>
                    <td class="r" data-label="Likely">{fmt::percent(t.p)}</td>
                    <td class="r" data-label="Doubt">{format!("{:.2} bits", t.entropy)}</td>
                    <td data-label="Candidates">{others}</td>
                </tr>
            }
        })
        .collect_view();
    view! {
        <div id="probe-result" class="answer pile near" role="status">
            <p class="small soft any">{format!("Written by {}.", p.model)}</p>
            <p>{format!("Average doubt: {:.2} bits, over the {} most likely candidates of each token. The real doubt is at least this.", p.mean_entropy, p.top)}</p>
            <p class="tokens">{tokens}</p>
            <p class="small key-row"><span class="d0">"under 0.5 bits"</span>" "<span class="d1">"0.5 to 1.5"</span>" "<span class="d2">"1.5 to 2.5"</span>" "<span class="d3">"over 2.5"</span></p>
            <details class="plain">
                <summary>"Show each token"</summary>
                <div class="tbl"><table class="fold"><thead><tr><th class="r">"No."</th><th>"Token"</th><th class="r">"Likely"</th><th class="r">"Doubt"</th><th>"Candidates"</th></tr></thead>
                    <tbody>{rows}</tbody></table></div>
            </details>
        </div>
    }
}

#[component]
fn BenchTool() -> impl IntoView {
    let app = app();
    let f = app.forms;
    let bench = app.pick(|s| s.bench.clone());
    let running = Memo::new(move |_| {
        bench.with(|b| b.as_ref().is_some_and(|b| b.status == BenchStatus::Running))
    });
    let start_blocked = Signal::derive(move || {
        if running.get() {
            Some("A speed test is already running.".to_owned())
        } else {
            app.state.with(|s| {
                let s = s.as_ref()?;
                let model = f.tool_model.get();
                let key = f.tool_profile.get();
                let Some(p) = profile_of(s, &key) else {
                    return Some(if key.is_empty() {
                        "No profile to test. Add one in the projects folder.".to_owned()
                    } else {
                        words::gone(&key)
                    });
                };
                let ids: Vec<&str> = p.models.iter().map(|m| m.id.as_str()).collect();
                (!ids.contains(&model.as_str())).then(|| {
                    format!(
                        "{key} does not use {model}. Choose one of its models: {}.",
                        ids.join(", ")
                    )
                })
            })
        }
    });
    let run = move |_| {
        let key = f.tool_profile.get_untracked();
        let Some((project, profile)) = key.split_once('/') else {
            return;
        };
        let checked = words::parse_tests(&f.bench_tests.get_untracked()).and_then(|tests| {
            let n = words::whole(&f.bench_n.get_untracked(), "Tokens per answer", 1, 4096)?;
            Ok((
                tests,
                n,
                words::whole(&f.bench_repeats.get_untracked(), "Repeats", 1, 20)?,
            ))
        });
        let (tests, n, repeats) = match checked {
            Ok(v) => v,
            Err(e) => return app.note("bench-start", true, e),
        };
        let model = f.tool_model.get_untracked();
        let mut body = json!({"project": project, "profile": profile, "model": model, "n_predict": n, "repeats": repeats});
        if !tests.is_empty() {
            body["tests"] = json!(tests);
        }
        let prompt = f.bench_prompt.get_untracked();
        if !prompt.trim().is_empty() {
            body["prompt"] = json!(prompt);
        }
        app.press("bench-start", "/api/bench/start", body, |_: &Value| None);
    };
    view! {
        <section class="card pile" aria-labelledby="h-bench">
            <h3 id="h-bench">"Speed test"</h3>
            <p class="small dim">
                "Measures a profile as it is, then each change alone, then puts the original back. It reloads the model many times, so it takes minutes. It never saves a setting."
            </p>
            <div class="row low">
                <Field label="Tokens per answer" name="bench-n" value=f.bench_n number=true />
                <Field label="Repeats" name="bench-repeats" value=f.bench_repeats number=true />
            </div>
            <label class="field"><span>"Changes to test, one per line"</span>
                <textarea name="bench-tests" data-field="bench-tests" rows="4" placeholder="cache-type-k = q8_0" prop:value=move || f.bench_tests.get()
                    on:input=move |e| f.bench_tests.set(event_target_value(&e))></textarea></label>
            <p class="small dim">"Left empty: context at 75%, compressed context memory (q8_0), drafting from repeated text (ngram-mod), and 2 slots."</p>
            <label class="field"><span>"Prompt"</span>
                <textarea name="bench-prompt" data-field="bench-prompt" rows="4" placeholder="Left empty: the built-in prompts" prop:value=move || f.bench_prompt.get()
                    on:input=move |e| f.bench_prompt.set(event_target_value(&e))></textarea></label>
            <div class="row">
                <Act act="bench-start" place="bench-start" class="primary" label="Start speed test" blocked=start_blocked run=run />
                <Act act="bench-cancel" place="bench-cancel" label="Cancel speed test"
                    blocked=Signal::derive(move || (!running.get()).then(|| "No speed test is running.".to_owned()))
                    run=move |_| app.press("bench-cancel", "/api/bench/cancel", json!({}), |_| Some("Cancelled. The original setup is being put back.".to_owned())) />
            </div>
            <Notes place="bench-start" />
            <Notes place="bench-cancel" />
            {move || bench.get().filter(|b| b.status != BenchStatus::Idle).map(bench_answer)}
        </section>
    }
}

fn bench_answer(b: Bench) -> impl IntoView {
    let (look, word) = match b.status {
        BenchStatus::Idle => ("off", "Not started"),
        BenchStatus::Running => ("busy", "Running"),
        BenchStatus::Done => ("good", "Done"),
        BenchStatus::Cancelled => ("off", "Cancelled"),
        BenchStatus::Failed => ("bad", "Failed"),
    };
    let running = b.status == BenchStatus::Running;
    let num = |v: Option<f64>, unit: &str| {
        v.map_or("not measured".to_owned(), |v| fmt::with_unit(v, unit))
    };
    let rows = b.results.into_iter().map(|r| {
        let what = r.change.map_or("As it is now".to_owned(), |c| format!("{} = {}", c.setting, c.value));
        let range = r.tps_low.zip(r.tps_high).map(|(a, b)| format!("{} to {}", fmt::short(a), fmt::short(b)));
        view! {
            <tr>
                <th scope="row">{what}{r.error.map(|e| view! { <span class="under"><b class="bad">{e}</b></span> })}</th>
                <td class="r" data-label="Speed">{num(r.tps, "tok/s")}</td>
                <td class="r" data-label="Lowest to highest">{range}</td>
                <td class="r" data-label="First token">{num(r.ttft_ms, "ms")}</td>
                <td class="r" data-label="Card memory">{num(r.vram_mib, "MiB")}</td>
                <td class="r" data-label="Spilled">{num(r.spill_mib, "MiB")}</td>
                <td data-label="Same text">{match r.same_output { None => "", Some(true) => "yes", Some(false) => "no, read it before you keep this" }}</td>
            </tr>
        }
    }).collect_view();
    view! {
        <div id="bench-result" class="answer pile near">
            <p>
                {status((look, word.to_owned()))}
                {format!(" · {} in {}/{}", b.model, b.project, b.profile)}
                {running.then(|| format!(" · {} of {} · {}", b.done, b.total, b.step))}
            </p>
            {b.error.map(|e| view! { <p class="say bad">{e}</p> })}
            {(!b.advice.is_empty()).then(|| view! { <p><b>"Advice: "</b>{b.advice}</p> })}
            {b.keep.map(|text| view! {
                <p>"To keep it: "{b.keep_where}</p>
                // One click marks all of it, ready to copy.
                <pre id="bench-keep" class="mono paste" tabindex="0" aria-label="The text to put there">{text}</pre>
            })}
            <div class="tbl"><table class="fold">
                <thead><tr><th>"Setting"</th><th class="r">"Speed"</th><th class="r">"Lowest to highest"</th><th class="r">"First token"</th>
                    <th class="r">"Card memory"</th><th class="r">"Spilled"</th><th>"Same text"</th></tr></thead>
                <tbody>{rows}</tbody>
            </table></div>
        </div>
    }
}
