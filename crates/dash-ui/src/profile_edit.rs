//! Adding, renaming and deleting profiles, from the end of the list that chooses one.
use crate::{app::*, parts::*, words};
use dash_types::Model;
use leptos::prelude::*;
use serde_json::json;

/// The slot of the form that adds, renames and deletes.
pub const EDIT: &str = "profile-edit";

/// What the form under the list does. The list's entries for these start with `*`, which no profile's key does.
#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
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

/// The profiles, and under them what can be done to the list itself.
#[component]
pub fn ProfileList(
    #[prop(into)] options: Signal<Vec<(String, String)>>,
    form: RwSignal<Option<Mode>>,
) -> impl IntoView {
    let value = app().forms.profile;
    let none = Memo::new(move |_| options.with(Vec::is_empty));
    let shown = Memo::new(move |_| {
        let mut all = with_chosen(options, value);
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
                {options_of(shown, value)}
                <optgroup label="Manage">
                    <option value="*add">"Add…"</option>
                    <option value="*rename" disabled=move || none.get()>"Rename…"</option>
                    <option value="*delete" disabled=move || none.get()>"Delete…"</option>
                </optgroup>
            </select>
        </label>
    }
}

/// Name, and where a new profile starts from. It stays open with the reason when the change is refused.
#[component]
pub fn ProfileForm(
    mode: Mode,
    form: RwSignal<Option<Mode>>,
    /// Key and words of each, as the list has them.
    profiles: Memo<Vec<(String, String)>>,
) -> impl IntoView {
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

    let blocked = Signal::derive(move || {
        let nothing = mode == Mode::Add && from.with(String::is_empty) && loaded.get() == 0;
        applying
            .get()
            .map(|a| words::being_set_up(&a))
            .or_else(|| nothing.then(|| "Load the models you want first.".to_owned()))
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
    let sources = Memo::new(move |_| {
        let now = loaded.get();
        let now = (now > 0).then(|| (String::new(), format!("Models loaded now ({now})")));
        let copies = profiles.get().into_iter();
        now.into_iter()
            .chain(copies.map(|(key, words)| (key, format!("Copy of {words}"))))
            .collect::<Vec<_>>()
    });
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
                <Choice label="Start from" name="profile-from" value=from options=sources />
                <Field label="Description (optional)" name="profile-about" value=about />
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
