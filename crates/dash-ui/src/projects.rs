//! Projects, their profiles, and who holds the card.
use crate::{
    app::*,
    fmt,
    models::{FitAnswer, fit},
    now::Queue,
    parts::*,
    profile::{Check, ProfileButtons},
    words,
};
use dash_types::*;
use leptos::prelude::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[component]
pub fn Projects() -> impl IntoView {
    let app = app();
    let ids = app.pick(|s| s.projects.iter().map(|p| p.id.clone()).collect::<Vec<_>>());
    let ready = app.pick(|s| s.ready);
    let has_old = app.pick(|s| {
        s.projects
            .iter()
            .any(|p| p.id == "default" && !p.profiles.is_empty())
    });
    let imported = |v: &Value| {
        let text = ["note", "message", "path", "file"]
            .iter()
            .find_map(|k| v.get(k).and_then(Value::as_str));
        Some(text.map_or(
            "Imported into projects/imported.toml. profiles.json is unchanged.".to_owned(),
            str::to_owned,
        ))
    };
    view! {
        <Queue />
        <section aria-labelledby="h-projects">
            <div class="head">
                <h2 id="h-projects">"Projects"</h2>
                <Show when=move || has_old.get()>
                    <Act act="projects-import" place="import" label="Import profiles.json"
                        title="Write each profile of profiles.json into projects/imported.toml. The original is kept."
                        run=move |_| app.press("import", "/api/projects/import", json!({}), imported) />
                </Show>
            </div>
            <Notes place="import" />
            <Check />
            {move || (ready.get() && ids.with(Vec::is_empty)).then(|| view! {
                <p class="dim">"No projects yet. Add a file such as projects/my-project.toml; it is read as soon as it is saved."</p>
            })}
            <For each=move || ids.get() key=|id| id.clone() let:id><ProjectPart id=id /></For>
        </section>
    }
}

#[component]
fn ProjectPart(id: String) -> impl IntoView {
    let app = app();
    let find = id.clone();
    let p = app.pick(move |s| {
        s.projects
            .iter()
            .find(|p| p.id == find)
            .cloned()
            .unwrap_or_default()
    });
    let names = Memo::new(move |_| {
        p.with(|p| {
            p.profiles
                .iter()
                .map(|p| p.name.clone())
                .collect::<Vec<_>>()
        })
    });
    let rules = move || {
        p.with(|p| {
            let mut out = vec![
                if p.allow_unattended {
                    "May take the card without asking you."
                } else {
                    "Asks for your Allow before it takes the card."
                }
                .to_owned(),
                if p.auto_restart {
                    "Restarts the server after a crash."
                } else {
                    "Does not restart the server after a crash."
                }
                .to_owned(),
            ];
            if !p.blocked_by.is_empty() {
                out.push(format!(
                    "Refused while these are up: {}.",
                    p.blocked_by.join(", ")
                ));
            }
            out.push(format!(
                "Engine: {}.",
                p.engine.as_deref().unwrap_or("default")
            ));
            out.join(" ")
        })
    };
    let origin = web_sys::window()
        .and_then(|w| w.location().origin().ok())
        .unwrap_or_default();
    let gateway = format!("{origin}/gw/{id}/v1");
    let owner = id.clone();
    view! {
        <article class="project" data-id=id.clone()>
            <h3>{let id = id.clone(); move || p.with(|p| if p.name.is_empty() { id.clone() } else { p.name.clone() })}</h3>
            {move || p.with(|p| p.error.clone()).map(|e| view! {
                <div class="note error" role="alert"><span>"This project's file could not be used. Fix it and save; it is read again at once. "{e}</span></div>
            })}
            // The rules of a file that could not be read are guesses.
            <Show when=move || p.with(|p| p.error.is_none())>
                <p class="dim">{rules}</p>
                <p class="dim">"Exact call counts: send this project's calls to "<span class="mono">{gateway.clone()}</span></p>
            </Show>
            <For each=move || names.get() key=|n| n.clone() let:name>
                <ProfilePart owner=owner.clone() name=name project=p />
            </For>
        </article>
    }
}

fn flags(f: &BTreeMap<String, String>) -> String {
    f.iter()
        .map(|(k, v)| format!("{k} = {v}"))
        .collect::<Vec<_>>()
        .join(", ")
}

#[component]
fn ProfilePart(owner: String, name: String, project: Memo<Project>) -> impl IntoView {
    let app = app();
    let key = format!("{owner}/{name}");
    let find = name.clone();
    let p = Memo::new(move |_| {
        project.with(|p| {
            p.profiles
                .iter()
                .find(|p| p.name == find)
                .cloned()
                .unwrap_or_default()
        })
    });
    let mine = key.clone();
    let on =
        app.pick(move |s| words::meant(s, s.profile.active.as_deref()).as_ref() == Some(&mine));
    let fit_key = StoredValue::new(format!("profile:{key}"));
    let body = json!({"profile": key.clone()});
    view! {
        <div class="profile" data-id=key.clone()>
            <h4>{name}{move || on.get().then(|| view! { <span class="tag">"set up now"</span> })}</h4>
            <p class="dim">{move || p.with(|p| p.description.clone())}</p>
            <ul>
                {move || p.with(|p| p.models.iter().map(|m| {
                    let mut bits = vec![m.ctx.map_or("context as set for the model".into(), |c| format!("context {}", fmt::count(c)))];
                    bits.push(m.slots.map_or("auto slots".into(), |n| fmt::plural(n as usize, "slot", "slots")));
                    bits.extend(m.min_tps.map(|t| format!("at least {} tok/s", fmt::short(t))));
                    bits.extend(Some(flags(&m.flags)).filter(|f| !f.is_empty()));
                    view! {
                        <li><b>{m.id.clone()}</b>{(!m.role.is_empty()).then(|| view! { <span class="tag">{m.role.clone()}</span> })}
                            <span class="dim">" "{bits.join(" · ")}</span></li>
                    }
                }).collect_view())}
            </ul>
            {move || p.with(|p| (!p.flags.is_empty()).then(|| view! { <p class="dim">"For all its models: "{flags(&p.flags)}</p> }))}
            <div class="row">
                <ProfileButtons key=key.clone() />
                <Act act="fit" id=Some(key.clone()) place=fit_key.get_value() label="Will it fit?" about=Some(key.clone())
                    title="Estimate the memory this profile needs. Loads nothing."
                    run=move |_| fit(app, &fit_key.get_value(), body.clone()) />
            </div>
            <Notes place=format!("p:{key}") />
            <FitAnswer key=fit_key.get_value() />
        </div>
    }
}
