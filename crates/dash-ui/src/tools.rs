//! Will it fit, how sure is it, what is faster. Each says what it does before it does it.
use crate::{
    app::*,
    fmt,
    models::{FitAnswer, Models, fit},
    parts::*,
    words,
};
use dash_types::*;
use leptos::prelude::*;
use serde_json::{Value, json};

#[component]
pub fn Tools() -> impl IntoView {
    view! {
        <FitTool />
        <ProbeTool />
        <BenchTool />
        <Models full=false />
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

#[component]
fn FitTool() -> impl IntoView {
    let app = app();
    let f = app.forms;
    let options = app.pick(|s| {
        let models = s
            .models
            .iter()
            .map(|m| (format!("m:{}", m.id), m.id.clone()));
        let profiles = s.projects.iter().flat_map(|p| {
            p.profiles.iter().map(move |f| {
                let key = format!("{}/{}", p.id, f.name);
                (format!("p:{key}"), format!("Profile {key}"))
            })
        });
        models.chain(profiles).collect::<Vec<_>>()
    });
    let is_model = Memo::new(move |_| f.fit_target.with(|t| t.starts_with("m:")));
    let run = move |_| {
        let target = f.fit_target.get_untracked();
        let body = match target.split_at_checked(2) {
            Some(("p:", key)) => Ok(json!({"profile": key})),
            Some(("m:", id)) => optional(&f.fit_ctx.get_untracked(), "Context", 512, 262_144)
                .and_then(|ctx| {
                    let slots = optional(&f.fit_slots.get_untracked(), "Slots", 1, 16)?;
                    Ok(json!({"model": id, "ctx": ctx, "slots": slots}))
                }),
            _ => Err("Choose a model or a profile first.".to_owned()),
        };
        match body {
            Ok(body) => fit(app, "tool-fit", body),
            Err(e) => app.note("tool-fit", true, e),
        }
    };
    view! {
        <section aria-labelledby="h-fit">
            <h2 id="h-fit">"Will it fit?"</h2>
            <p class="dim">"Estimates the card memory a model or a profile needs. Loads nothing."</p>
            <div class="row filters">
                <Choice label="Model or profile" name="fit-target" value=f.fit_target options=options />
                <Show when=move || is_model.get()>
                    <Field label="Context per request" name="fit-ctx" value=f.fit_ctx number=true list="ctx-choices" placeholder="as set" />
                    <Field label="Slots" name="fit-slots" value=f.fit_slots number=true placeholder="as set" />
                </Show>
                <Act act="fit" place="tool-fit" class="primary" label="Estimate" run=run />
            </div>
            <FitAnswer key="tool-fit" />
        </section>
    }
}

#[component]
fn ProbeTool() -> impl IntoView {
    let app = app();
    let f = app.forms;
    // Every model is listed, or a reload would change the choice while a prompt is being typed.
    let options = app.pick(|s| {
        let mut all: Vec<_> = s
            .models
            .iter()
            .map(|m| (m.status != "loaded", m.id.clone()))
            .collect();
        all.sort();
        all.into_iter()
            .map(|(out, id)| {
                (
                    id.clone(),
                    if out {
                        format!("{id} (not loaded)")
                    } else {
                        id
                    },
                )
            })
            .collect::<Vec<_>>()
    });
    let blocked = Memo::new(move |_| {
        let id = f.probe_model.get();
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
        let body = json!({"model": f.probe_model.get_untracked(), "prompt": prompt, "n_predict": n, "top": top});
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
        <section aria-labelledby="h-probe">
            <h2 id="h-probe">"Probe"</h2>
            <p class="dim">"Continues one prompt and shows how sure the model was of each token. Uses a loaded model, and never loads one."</p>
            <div class="row filters">
                <Choice label="Model" name="probe-model" value=f.probe_model options=options />
                <Field label="Tokens to write" name="probe-n" value=f.probe_n number=true />
                <Field label="Candidates per token" name="probe-top" value=f.probe_top number=true />
            </div>
            <label class="tall"><span>"Prompt"</span>
                <textarea name="probe-prompt" rows="4" prop:value=move || f.probe_prompt.get()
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
                    <td class="num" data-label="No.">{i + 1}</td>
                    <td class="mono" data-label="Token">"“"{visible(&t.text)}"”"</td>
                    <td class="num" data-label="Likely">{fmt::percent(t.p)}</td>
                    <td class="num" data-label="Doubt">{format!("{:.2} bits", t.entropy)}</td>
                    <td data-label="Candidates">{others}</td>
                </tr>
            }
        })
        .collect_view();
    view! {
        <div id="probe-result" class="answer" role="status">
            <p>{format!("Average doubt: {:.2} bits, over the {} most likely candidates of each token. The real doubt is at least this.", p.mean_entropy, p.top)}</p>
            <p class="tokens">{tokens}</p>
            <p class="dim key-row"><span class="d0">"under 0.5 bits"</span>" "<span class="d1">"0.5 to 1.5"</span>" "<span class="d2">"1.5 to 2.5"</span>" "<span class="d3">"over 2.5"</span></p>
            <details>
                <summary>"Show each token"</summary>
                <table class="stack"><thead><tr><th class="num">"No."</th><th>"Token"</th><th class="num">"Likely"</th><th class="num">"Doubt"</th><th>"Candidates"</th></tr></thead>
                    <tbody>{rows}</tbody></table>
            </details>
        </div>
    }
}

#[component]
fn BenchTool() -> impl IntoView {
    let app = app();
    let f = app.forms;
    // One entry per model of each profile: the three belong together.
    let options = app.pick(|s| {
        let mut all: Vec<_> = s
            .projects
            .iter()
            .flat_map(|p| {
                p.profiles.iter().flat_map(move |f| {
                    let on = words::is_profile(
                        s.profile.active.as_deref(),
                        &format!("{}/{}", p.id, f.name),
                    );
                    f.models.iter().map(move |m| {
                        (
                            !on,
                            json!([p.id, f.name, m.id]).to_string(),
                            format!("{} in {}/{}", m.id, p.id, f.name),
                        )
                    })
                })
            })
            .collect();
        // The profile in use comes first: it is the one most likely to be tested.
        all.sort_by_key(|o| o.0);
        all.into_iter()
            .map(|(_, key, words)| (key, words))
            .collect::<Vec<_>>()
    });
    let bench = app.pick(|s| s.bench.clone());
    let running = Memo::new(move |_| {
        bench.with(|b| b.as_ref().is_some_and(|b| b.status == BenchStatus::Running))
    });
    let start_blocked = Signal::derive(move || {
        if running.get() {
            Some("A speed test is already running.".to_owned())
        } else {
            options
                .with(Vec::is_empty)
                .then(|| "No profile to test. Add one in the projects folder.".to_owned())
        }
    });
    let run = move |_| {
        let Ok(target) = serde_json::from_str::<[String; 3]>(&f.bench_target.get_untracked())
        else {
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
        let [project, profile, model] = target;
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
        <section aria-labelledby="h-bench">
            <h2 id="h-bench">"Speed test"</h2>
            <p class="dim">
                "Measures a profile as it is, then each change alone, then puts the original back. It reloads the model many times, so it takes minutes. It never saves a setting."
            </p>
            <div class="row filters">
                <Choice label="Model and profile" name="bench-target" value=f.bench_target options=options />
                <Field label="Tokens per answer" name="bench-n" value=f.bench_n number=true />
                <Field label="Repeats" name="bench-repeats" value=f.bench_repeats number=true />
            </div>
            <details>
                <summary>"Choose the changes and the prompt"</summary>
                <label class="tall"><span>"Changes to test, one per line"</span>
                    <textarea name="bench-tests" rows="4" placeholder="cache-type-k = q8_0" prop:value=move || f.bench_tests.get()
                        on:input=move |e| f.bench_tests.set(event_target_value(&e))></textarea></label>
                <p class="dim">"Left empty: context at 75%, compressed context memory (q8_0), drafting from repeated text (ngram-mod), and 2 slots."</p>
                <label class="tall"><span>"Prompt"</span>
                    <textarea name="bench-prompt" rows="4" placeholder="Left empty: the built-in prompts" prop:value=move || f.bench_prompt.get()
                        on:input=move |e| f.bench_prompt.set(event_target_value(&e))></textarea></label>
            </details>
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
        BenchStatus::Idle => ("off", "not started"),
        BenchStatus::Running => ("busy", "running"),
        BenchStatus::Done => ("good", "done"),
        BenchStatus::Cancelled => ("off", "cancelled"),
        BenchStatus::Failed => ("bad", "failed"),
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
                <td class="name">{what}{r.error.map(|e| view! { <span class="under say bad">{e}</span> })}</td>
                <td class="num" data-label="Speed">{num(r.tps, "tok/s")}</td>
                <td class="num" data-label="Lowest to highest">{range}</td>
                <td class="num" data-label="First token">{num(r.ttft_ms, "ms")}</td>
                <td class="num" data-label="Card memory">{num(r.vram_mib, "MiB")}</td>
                <td class="num" data-label="Spilled">{num(r.spill_mib, "MiB")}</td>
                <td data-label="Same text">{match r.same_output { None => "", Some(true) => "yes", Some(false) => "no, read it before you keep this" }}</td>
            </tr>
        }
    }).collect_view();
    view! {
        <div id="bench-result" class="answer">
            <p>
                <b class=format!("say {look}")>{word}</b>
                {format!(" · {} in {}/{}", b.model, b.project, b.profile)}
                {running.then(|| format!(" · {} of {} · {}", b.done, b.total, b.step))}
            </p>
            {b.error.map(|e| view! { <p class="say bad">{e}</p> })}
            {(!b.advice.is_empty()).then(|| view! { <p><b>"Advice: "</b>{b.advice}</p> })}
            {b.recommended.map(|c| view! { <p>"To keep it, put "<span class="mono">{format!("{} = {}", c.setting, c.value)}</span>" in the profile's file."</p> })}
            <table class="stack">
                <thead><tr><th>"Setting"</th><th class="num">"Speed"</th><th class="num">"Lowest to highest"</th><th class="num">"First token"</th>
                    <th class="num">"Card memory"</th><th class="num">"Spilled"</th><th>"Same text"</th></tr></thead>
                <tbody>{rows}</tbody>
            </table>
        </div>
    }
}
