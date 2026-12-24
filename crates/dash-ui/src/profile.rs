//! Setting up a profile and checking it: the first thing the old page offered.
use crate::{app::*, fmt, parts::*, top::answer_note, words};
use dash_types::*;
use leptos::{prelude::*, task::spawn_local};
use serde_json::json;

fn slot_of(key: &str) -> String {
    format!("p:{key}")
}

#[component]
pub fn Profiles() -> impl IntoView {
    let app = app();
    let f = app.forms;
    let names = app.pick(|s| s.profile.names.clone());
    let active = app.pick(|s| {
        let named = s.profile.active.as_deref();
        words::meant(s, named).or(named.map(str::to_owned))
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
    // Starts on the profile that is set up. After that the choice is the user's.
    Effect::new(move |_| {
        let on = active.get();
        if f.profile.with_untracked(String::is_empty)
            && let Some(p) =
                on.filter(|on| names.with(|all| all.iter().any(|p| words::profile_key(p) == *on)))
        {
            f.profile.set(p);
        }
    });
    let current = Memo::new(move |_| {
        f.profile
            .with(|k| names.with(|all| all.iter().find(|p| words::profile_key(p) == *k).cloned()))
    });
    let empty = Memo::new(move |_| names.with(Vec::is_empty));
    let ready = app.pick(|s| s.ready);
    view! {
        <section aria-labelledby="h-profiles">
            <div class="head">
                <h2 id="h-profiles">"Test profiles"</h2>
                <Show when=move || !empty.get()>
                    <div class="row">
                        <Choice label="Profile" name="profile" value=f.profile options=options />
                        <ProfileButtons key=f.profile />
                    </div>
                </Show>
            </div>
            <Notes place=Signal::derive(move || slot_of(&f.profile.get())) />
            <p class="dim">
                {move || (ready.get() && empty.get()).then_some("No profiles yet. Add them to profiles.json, or a file in the projects folder.")}
                {move || current.get().map(|p| p.description)}
                {move || active.get().map(|a| view! { <span class="tag">"set up now: "{a}</span> })}
            </p>
            <Check />
        </section>
    }
}

/// Set up and Check for one profile.
#[component]
pub fn ProfileButtons(#[prop(into)] key: Signal<String>) -> impl IntoView {
    let app = app();
    let applying = app.pick(|s| s.profile.applying.clone());
    let meant = app.pick(|s| words::meant(s, s.profile.applying.as_deref()));
    let this = Memo::new(move |_| meant.with(|m| key.with(|k| m.as_ref() == Some(k))));
    let slot = Signal::derive(move || slot_of(&key.get()));
    let id = Signal::derive(move || Some(key.get()));
    let blocked = Signal::derive(move || {
        applying
            .get()
            .map(|a| format!("{a} is being set up. Press Stop server to end that."))
    });
    view! {
        <Act act="profile-apply" id=id place=slot class="primary" about=id
            title="Start the server with this profile's settings and load its models"
            label=Signal::derive(move || if this.get() { "Setting up…" } else { "Set up" }.to_owned())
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
    app.busy.update(|b| {
        b.insert(slot.clone());
    });
    spawn_local(async move {
        let path = format!("/api/profile/ready?name={}", fmt::url(&key));
        let answer = crate::net::get::<Readiness>(&path, 60_000).await;
        app.busy.update(|b| {
            b.remove(&slot);
        });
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
    move || last.get().map(verdict)
}

fn verdict(c: Readiness) -> impl IntoView {
    let free = c.gpu.as_ref().map_or(String::new(), |g| {
        format!(" · {} VRAM free", fmt::gb(g.free_mib))
    });
    let asked = |real: Option<String>, asked: Option<String>| {
        format!(
            "{}{}",
            real.unwrap_or("?".into()),
            asked.map_or(String::new(), |a| format!(" / {a}"))
        )
    };
    let list = |items: Vec<String>, look: &'static str| {
        (!items.is_empty()).then(|| view! { <ul class=format!("say {look}")>{items.into_iter().map(|p| view! { <li>{p}</li> }).collect_view()}</ul> })
    };
    let rows = c.models.into_iter().map(|m| view! {
        <tr>
            <td class="name">{m.id}{(!m.role.is_empty()).then(|| view! { <span class="tag">{m.role}</span> })}</td>
            <td data-label="Status">{m.status}</td>
            <td class="num" data-label="Context (real / asked)">{asked(m.ctx.map(fmt::count), m.ctx_asked.map(fmt::count))}</td>
            <td class="num" data-label="Slots (real / asked)">{asked(m.slots.map(|s| s.to_string()), m.slots_asked.map(|s| s.to_string()))}</td>
            <td class="num" data-label="VRAM on card">{m.vram_dedicated_mib.map_or("?".into(), fmt::gb)}</td>
            <td class="num" data-label="Spilled to system memory">{m.vram_shared_mib.map_or("?".into(), fmt::mem)}</td>
            <td data-label="Test">{match m.test {
                None => "not tested".to_owned(),
                Some(t) => match (t.ok, t.error) {
                    (true, _) => format!("passed, {} tok/s", fmt::short(t.tps)),
                    (_, Some(e)) => format!("failed: {e}"),
                    _ => format!("failed: {} tok/s, needs {}", fmt::short(t.tps), t.min_tps.map_or("some output".into(), fmt::short)),
                },
            }}</td>
        </tr>
    }).collect_view();
    view! {
        <div id="check">
            <p id="check-verdict" data-ready=if c.ready { "1" } else { "0" }>
                <b class=if c.ready { "say good" } else { "say bad" }>
                    {c.profile.unwrap_or("No profile".into())}": "{if c.ready { "ready" } else { "not ready" }}
                </b>
                <span class="dim">" · checked "{c.time.replace('T', " ")}{free}</span>
            </p>
            {list(c.problems, "bad")}
            {list(c.warnings, "read")}
            <table class="stack">
                <thead><tr><th>"Model"</th><th>"Status"</th><th class="num">"Context (real / asked)"</th>
                    <th class="num">"Slots (real / asked)"</th><th class="num">"VRAM on card"</th>
                    <th class="num">"Spilled to system memory"</th><th>"Test"</th></tr></thead>
                <tbody>{rows}</tbody>
            </table>
        </div>
    }
}
