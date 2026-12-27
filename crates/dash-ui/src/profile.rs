//! Setting up a profile and checking it.
use crate::{app::*, fmt, parts::*, top::answer_note, words};
use dash_types::*;
use leptos::{prelude::*, task::spawn_local};
use serde_json::json;

fn slot_of(key: &str) -> String {
    format!("p:{key}")
}

/// The slot of the form that adds, renames and deletes.
const EDIT: &str = "profile-edit";

/// What the form under the list does. The list's entries for these start with `*`, which no profile's key does.
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Add,
    Rename,
    Delete,
}

fn file_of(project: &str) -> String {
    match project {
        "default" => "profiles.json".to_owned(),
        id => format!("projects/{id}.toml"),
    }
}

#[component]
pub fn Profiles() -> impl IntoView {
    let app = app();
    let f = app.forms;
    let names = app.pick(|s| s.profile.names.clone());
    let active = app.pick(|s| {
        let named = s.profile.active.as_deref();
        words::active(s).or(named.map(str::to_owned))
    });
    let options = Memo::new(move |_| {
        names.with(|all| {
            let twice = |n: &str| all.iter().filter(|p| p.name == n).count() > 1;
            all.iter()
                .map(|p| {
                    let words = if twice(&p.name) {
                        format!("{} ({})", p.name, p.project)
                    } else {
                        p.name.clone()
                    };
                    (words::profile_key(p), words)
                })
                .collect::<Vec<_>>()
        })
    });
    // Starts on the profile that is set up, or else the first. After that the choice is the user's.
    Effect::new(move |_| {
        let on = active.get();
        let start = names.with(|all| {
            let set_up = all
                .iter()
                .find(|p| Some(words::profile_key(p)) == on)
                .or_else(|| all.first());
            set_up.map(words::profile_key)
        });
        if f.profile.with_untracked(String::is_empty)
            && let Some(p) = start
        {
            f.profile.set(p);
        }
    });
    let form = RwSignal::new(None::<Mode>);
    let current = Memo::new(move |_| {
        f.profile
            .with(|k| names.with(|all| all.iter().find(|p| words::profile_key(p) == *k).cloned()))
    });
    let empty = Memo::new(move |_| names.with(Vec::is_empty));
    let ready = app.pick(|s| s.ready);
    view! {
        <section class="card pile" aria-labelledby="h-profiles">
            <h2 id="h-profiles">"Test profile"</h2>
            {move || (ready.get() && empty.get()).then(|| view! {
                <p class="empty">"No profiles yet. Choose Add in the list below, or put a file in the projects folder."</p>
            })}
            <Show when=move || ready.get() || !empty.get()>
                <ProfileList options=options form=form />
            </Show>
            {move || form.get().map(|mode| view! { <ProfileForm mode=mode form=form /> })}
            <Notes place=Signal::stored(EDIT.to_owned()) />
            <Show when=move || !empty.get()>
                <p class="small soft">
                    {move || current.get().map(|p| p.description)}
                    " "
                    {move || active.get().map(|a| view! { <span class="tag">"set up now: "{options.with(|o| o.iter().find(|o| o.0 == a).map_or(a.clone(), |o| o.1.clone()))}</span> })}
                </p>
            </Show>
            <Check />
            <Show when=move || !empty.get()>
                <div class="row"><ProfileButtons key=f.profile /></div>
            </Show>
            <Notes place=Signal::derive(move || slot_of(&f.profile.get())) />
        </section>
    }
}

/// The profiles, and under them what can be done to the list itself.
#[component]
fn ProfileList(
    #[prop(into)] options: Signal<Vec<(String, String)>>,
    form: RwSignal<Option<Mode>>,
) -> impl IntoView {
    let value = app().forms.profile;
    let none = Memo::new(move |_| options.with(Vec::is_empty));
    let shown = Memo::new(move |_| {
        let mut all = options.get();
        value.with(|v| {
            if !v.is_empty() && all.iter().all(|o| o.0 != *v) {
                all.push((v.clone(), format!("{v} (not there now)")));
            }
        });
        if all.is_empty() {
            all.push((String::new(), "No profiles yet".to_owned()));
        }
        all
    });
    let choose = move |e| {
        let picked = event_target_value(&e);
        let mode = match picked.as_str() {
            "*add" => Some(Mode::Add),
            "*rename" => Some(Mode::Rename),
            "*delete" => Some(Mode::Delete),
            _ => None,
        };
        if mode.is_some() {
            // An action is not a choice: the list goes on showing the profile it is about.
            event_target::<web_sys::HtmlSelectElement>(&e).set_value(&value.get_untracked());
        } else {
            value.set(picked);
        }
        form.set(mode);
    };
    view! {
        <label class="field">
            <span>"Profile"</span>
            <select name="profile" data-field="profile" on:change=choose>
                <For each=move || shown.get() key=|o| o.clone() let:option>
                    <option value=option.0.clone() prop:selected={
                        let mine = option.0.clone();
                        move || value.with(|v| *v == mine)
                    }>{option.1.clone()}</option>
                </For>
                <optgroup label="Manage">
                    <option value="*add">"Add…"</option>
                    <option value="*rename" disabled=move || none.get()>"Rename…"</option>
                    <option value="*delete" disabled=move || none.get()>"Delete…"</option>
                </optgroup>
            </select>
        </label>
    }
}

#[component]
fn ProfileForm(mode: Mode, form: RwSignal<Option<Mode>>) -> impl IntoView {
    let app = app();
    let value = app.forms.profile;
    let names = app.pick(|s| s.profile.names.clone());
    let loaded = app.pick(|s| {
        let up = |m: &&Model| m.status == "loaded" || m.status == "sleeping";
        s.models.iter().filter(up).count()
    });
    let applying = app.pick(|s| s.profile.applying.clone());
    // The profile the form is about, as it was when the form opened.
    let key = value.get_untracked();
    let this = names.with_untracked(|all| {
        all.iter()
            .find(|p| words::profile_key(p) == key)
            .cloned()
            .unwrap_or_default()
    });
    let name = RwSignal::new(if mode == Mode::Rename {
        this.name.clone()
    } else {
        String::new()
    });
    let about = RwSignal::new(String::new());
    let from = RwSignal::new(if loaded.get_untracked() > 0 {
        String::new()
    } else {
        key.clone()
    });
    let set_up = app
        .pick(words::active)
        .get_untracked()
        .is_some_and(|a| a == key);

    let input = NodeRef::<leptos::html::Input>::new();
    Effect::new(move |_| {
        if let Some(e) = input.get() {
            let _ = e.focus();
        }
    });
    let close = move || {
        app.clear(EDIT);
        form.set(None);
    };

    let blocked = Signal::derive({
        move || {
            let nothing = mode == Mode::Add && from.with(String::is_empty) && loaded.get() == 0;
            applying
                .get()
                .map(|a| format!("{a} is being set up. Press Stop server to end that."))
                .or_else(|| nothing.then(|| "Load the models you want first.".to_owned()))
        }
    });
    let save = Callback::new({
        let key = key.clone();
        move |()| {
            if blocked.with_untracked(Option::is_some) {
                return;
            }
            let (path, body) = match mode {
                Mode::Add => {
                    let from = from.get_untracked();
                    let from = (!from.is_empty()).then_some(from);
                    let body = json!({"name": name.get_untracked(), "from": from, "description": about.get_untracked()});
                    ("/api/profile/add", body)
                }
                Mode::Rename => (
                    "/api/profile/rename",
                    json!({"name": key, "to": name.get_untracked()}),
                ),
                Mode::Delete => ("/api/profile/delete", json!({"name": key})),
            };
            // What the list shows once this is done: the new name, or after a delete another profile.
            let other = names.with_untracked(|all| {
                let mut keys = all.iter().map(words::profile_key);
                keys.find(|k| *k != key).unwrap_or_default()
            });
            app.press(EDIT, path, body, move |answer| {
                let made = answer.get("name").and_then(|n| n.as_str());
                value.set(match mode {
                    Mode::Delete => other,
                    _ => made.unwrap_or_default().to_owned(),
                });
                form.set(None);
                None
            });
        }
    });

    let (title, button) = match mode {
        Mode::Add => ("New profile", "Create"),
        Mode::Rename => ("Rename profile", "Save name"),
        Mode::Delete => ("Delete profile", "Delete"),
    };
    let file = file_of(&this.project);
    let says = match mode {
        Mode::Add => None,
        Mode::Rename => Some(format!(
            "New name for “{}” in {file}. Programs that ask for it by name need the new one.",
            this.name
        )),
        Mode::Delete => Some(format!(
            "Delete “{}” from {file}?{} This cannot be undone.",
            this.name,
            if set_up {
                " It is set up now: the server and its models keep running."
            } else {
                ""
            }
        )),
    };
    // A copy stays in the file of the one it is made from.
    let goes_to = move || {
        let project = from.with(|k| {
            names.with(|all| {
                let found = all.iter().find(|p| words::profile_key(p) == *k);
                found.map_or("default".to_owned(), |p| p.project.clone())
            })
        });
        format!("It is written into {}.", file_of(&project))
    };
    let sources = move || {
        let mut all = Vec::new();
        if loaded.get() > 0 {
            all.push((
                String::new(),
                format!("Models loaded now ({})", loaded.get()),
            ));
        }
        names.with(|n| {
            all.extend(
                n.iter()
                    .map(|p| (words::profile_key(p), format!("Copy of {}", p.name))),
            )
        });
        all
    };
    let keys = move |e: web_sys::KeyboardEvent| match e.key().as_str() {
        "Escape" => close(),
        "Enter" if event_target::<web_sys::Element>(&e).tag_name() == "INPUT" => save.run(()),
        _ => {}
    };

    view! {
        <div class="inset" role="group" aria-label=title on:keydown=keys>
            <h3>{title}</h3>
            {says.map(|t| view! { <p class="small soft">{t}</p> })}
            {(mode != Mode::Delete).then(|| view! {
                <label class="field"><span>"Name"</span>
                    <input data-field="profile-name" type="text" maxlength="40" autocomplete="off" node_ref=input
                        prop:value=move || name.get()
                        on:input=move |e| name.set(event_target_value(&e)) />
                </label>
            })}
            {(mode == Mode::Add).then(|| view! {
                <label class="field"><span>"Start from"</span>
                    <select data-field="profile-from" on:change=move |e| from.set(event_target_value(&e))>
                        <For each=sources key=|o| o.clone() let:option>
                            <option value=option.0.clone() prop:selected={
                                let mine = option.0.clone();
                                move || from.with(|v| *v == mine)
                            }>{option.1.clone()}</option>
                        </For>
                    </select>
                </label>
                <label class="field"><span>"Description (optional)"</span>
                    <input data-field="profile-about" type="text" maxlength="200" autocomplete="off"
                        prop:value=move || about.get()
                        on:input=move |e| about.set(event_target_value(&e)) />
                </label>
                <p class="small soft">{goes_to}</p>
            })}
            <div class="row">
                <Act act="profile-save" place=Signal::stored(EDIT.to_owned()) class="primary" label=Signal::stored(button.to_owned())
                    blocked=blocked run=save />
                <button type="button" data-act="profile-cancel" on:click=move |_| close()>"Cancel"</button>
            </div>
        </div>
    }
}

/// Set up and Check for one profile.
#[component]
pub fn ProfileButtons(#[prop(into)] key: Signal<String>) -> impl IntoView {
    let app = app();
    let applying = app.pick(|s| s.profile.applying.clone());
    let meant = app.pick(|s| {
        let p = &s.profile;
        words::meant(s, p.applying.as_deref(), p.applying_project.as_deref())
    });
    let this = Memo::new(move |_| meant.with(|m| key.with(|k| m.as_ref() == Some(k))));
    let active = app.pick(words::active);
    let again = Memo::new(move |_| active.with(|a| key.with(|k| a.as_ref() == Some(k))));
    let slot = Signal::derive(move || slot_of(&key.get()));
    let id = Signal::derive(move || Some(key.get()));
    let known = app.pick(|s| {
        let names = s.profile.names.iter();
        names.map(words::profile_key).collect::<Vec<_>>()
    });
    let blocked = Signal::derive(move || {
        let gone = key.with(|k| (!known.with(|all| all.contains(k))).then(|| words::gone(k)));
        applying
            .get()
            .map(|a| format!("{a} is being set up. Press Stop server to end that."))
            .or(gone)
    });
    view! {
        <Act act="profile-apply" id=id place=slot class="primary" about=id
            title="Start the server with this profile's settings and load its models"
            label=Signal::derive(move || if this.get() { "Setting up…" } else if again.get() { "Set up again" } else { "Set up" }.to_owned())
            blocked=blocked
            run=move |_| {
                let k = key.get_untracked();
                app.press(&slot_of(&k), "/api/profile/apply", json!({"name": k}), answer_note);
            } />
        <Act act="profile-check" id=id place=slot label="Check" about=id
            title="Check the loaded models against the profile. Changes nothing."
            blocked=blocked
            run=move |_| check(app, key.get_untracked()) />
    }
}

fn check(app: App, key: String) {
    let slot = slot_of(&key);
    app.clear(&slot);
    app.lock(&slot, true);
    spawn_local(async move {
        let path = format!("/api/profile/ready?name={}", fmt::url(&key));
        let answer = crate::net::get::<Readiness>(&path, 60_000).await;
        app.lock(&slot, false);
        match answer {
            Ok(r) => app.checked.set(Some(r)),
            Err(e) => app.note(&slot, true, e),
        }
        app.refresh().await;
    });
}

/// The last check of any profile, by whoever asked for it.
#[component]
pub fn Check() -> impl IntoView {
    let app = app();
    let held = app.pick(|s| s.profile.check.clone());
    let last = Memo::new(move |_| match (held.get(), app.checked.get()) {
        // Times are written alike, year first, so the later one sorts last.
        (Some(a), Some(b)) => Some(if b.time >= a.time { b } else { a }),
        (a, b) => a.or(b),
    });
    // The name alone, unless two projects have a profile of that name.
    let name = app.pick(move |s| {
        last.with(|c| {
            let c = c.as_ref()?;
            let name = c.profile.as_deref()?;
            Some(words::profile_name(s, c.project.as_deref(), name))
        })
    });
    move || last.get().map(|c| verdict(c, name.get()))
}

fn verdict(c: Readiness, name: Option<String>) -> impl IntoView {
    let line = |mark: &'static str, look: &'static str, what: AnyView| {
        view! { <li><span class=format!("mark {look}") aria-hidden="true">{mark}</span><span>{what}</span></li> }
    };
    let models = c
        .models
        .into_iter()
        .map(|m| {
            let good = m.status == "loaded" && m.test.as_ref().is_none_or(|t| t.ok);
            let spill = m.vram_shared_mib.filter(|v| *v > 300.0);
            let mut bits = Vec::new();
            bits.extend(m.ctx.map(|c| {
                let asked = m.ctx_asked.filter(|a| *a != c);
                format!(
                    "{} context{}",
                    fmt::count(c),
                    asked.map_or(String::new(), |a| format!(" (asked {})", fmt::count(a)))
                )
            }));
            bits.extend(m.slots.map(|n| {
                let asked = m.slots_asked.filter(|a| *a != n);
                format!(
                    "{}{}",
                    fmt::plural(n as usize, "slot", "slots"),
                    asked.map_or(String::new(), |a| format!(" (asked {a})"))
                )
            }));
            bits.extend(
                m.vram_dedicated_mib
                    .map(|v| format!("{} on the card", fmt::mem(v))),
            );
            bits.extend(spill.map(|v| format!("{} spilled to system memory", fmt::mem(v))));
            bits.push(match m.test {
                None => "not tested".to_owned(),
                Some(t) => match (t.ok, t.error) {
                    (true, _) => format!("test passed at {} tok/s", fmt::short(t.tps)),
                    (_, Some(e)) => format!("test failed: {e}"),
                    _ => format!(
                        "test failed: {} tok/s, needs {}",
                        fmt::short(t.tps),
                        t.min_tps.map_or("some output".into(), fmt::short)
                    ),
                },
            });
            let (title, rest) = if m.role.is_empty() {
                (m.id, String::new())
            } else {
                (m.role, format!(" {}", m.id))
            };
            let (mark, look) = if good {
                ("✓", "good")
            } else {
                ("✕", "bad")
            };
            line(
                mark,
                look,
                view! { <b>{title}</b>{rest}" "{m.status}": "{bits.join(", ")} }.into_any(),
            )
        })
        .collect_view();
    let says = |all: Vec<String>, mark: &'static str, look: &'static str| {
        all.into_iter()
            .map(|t| line(mark, look, t.into_any()))
            .collect_view()
    };
    let when = c
        .time
        .split_once(['T', ' '])
        .map_or(c.time.clone(), |t| t.1.to_owned());
    let free = c.gpu.as_ref().map_or(String::new(), |g| {
        format!(" · {} free", fmt::gb(g.free_mib))
    });
    view! {
        <div id="check" class="pile near">
            <div id="check-verdict" class="verdict row apart" data-ready=if c.ready { "1" } else { "0" }>
                {status((
                    if c.ready { "good" } else { "bad" },
                    format!("{}: {}", name.unwrap_or("No profile".into()), if c.ready { "ready" } else { "not ready" }),
                ))}
                <span class="tiny soft">{format!("checked {when}{free}")}</span>
            </div>
            <ul class="checks">{models}{says(c.problems, "✕", "bad")}{says(c.warnings, "!", "read")}</ul>
        </div>
    }
}
