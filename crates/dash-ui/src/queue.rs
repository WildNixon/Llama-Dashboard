//! Who holds the card, and who waits for it.
use crate::{app::*, fmt, parts::*, words};
use dash_types::*;
use leptos::prelude::*;
use serde_json::json;

/// Who holds the card and who waits for it. Allow and Deny are at the top of the page, once.
#[component]
pub fn Queue() -> impl IntoView {
    let app = app();
    let ids = app.pick(|s| {
        s.lease
            .holder
            .iter()
            .chain(&s.lease.queue)
            .map(|l| l.id.clone())
            .collect::<Vec<_>>()
    });
    view! {
        <section class="card pile near" aria-labelledby="h-queue">
            <h2 id="h-queue">"Queue for the card"</h2>
            {move || ids.with(Vec::is_empty).then(|| view! { <p class="empty">"The card is free. No project is waiting."</p> })}
            <ol class="list small">
                <For each=move || ids.get() key=|id| id.clone() let:id>
                    <QueueRow id=id />
                </For>
            </ol>
        </section>
    }
}

#[component]
fn QueueRow(id: String) -> impl IntoView {
    let app = app();
    let find = id.clone();
    let row = app.pick(move |s| {
        let l = s
            .lease
            .holder
            .iter()
            .chain(&s.lease.queue)
            .find(|l| l.id == find)
            .cloned()
            .unwrap_or_default();
        let name = words::project_name(s, &l.project);
        let holds = s.lease.holder.as_ref().is_some_and(|h| h.id == find);
        (l, name, holds)
    });
    let slot = StoredValue::new(format!("lease:{id}"));
    let id = StoredValue::new(id);
    let about = Signal::derive(move || Some(row.with(|r| r.1.clone())));
    let status = Memo::new(move |_| row.with(|r| r.0.status));
    let button = move || {
        match (status.get(), row.with(|r| r.2)) {
        (LeaseStatus::NeedsAllow, _) => view! { <span class="tiny dim">"Allow or Deny at the top of the page"</span> }.into_any(),
        (_, true) => view! {
            <Act act="release" id=Some(id.get_value()) place=slot.get_value() class="sm" label="Release" about=about
                title="End this project's hold on the card. Its models stay loaded until someone needs the card."
                run=move |_| app.press(&slot.get_value(), "/api/lease/release", json!({"id": id.get_value()}), |_| None) />
        }.into_any(),
        _ => view! {
            <Act act="deny" id=Some(id.get_value()) place=slot.get_value() class="sm" label="Deny" about=about
                title="Take this project out of the queue"
                run=move |_| app.press(&slot.get_value(), "/api/lease/deny", json!({"id": id.get_value()}), |_| None) />
        }.into_any(),
    }
    };
    view! {
        <li data-id=id.get_value()>
            <div class="body">
                <b>{move || row.with(|r| r.1.clone())}</b>
                <span class="tiny dim">{move || row.with(|r| r.0.profile.clone())}</span>
            </div>
                <Status badge=Signal::derive(move || {
                    let (l, _, _) = row.get();
                    let (look, word) = words::lease(l.status);
                    (look, l.place.filter(|_| l.status == LeaseStatus::Queued).map_or(word.clone(), |p| format!("{word}, place {p}")))
                }) />
                {button}
            <p class="tiny dim any">
                {move || {
                    let (l, _, _) = row.get();
                    let now = app.now.get();
                    let mut bits = vec![format!("for {}", fmt::span(now - l.since))];
                    bits.extend(l.implicit.then(|| "set up from this page or by the old address".to_owned()));
                    bits.extend(l.expires.filter(|_| l.status == LeaseStatus::Active).map(|e| format!("ends in {} unless it is used", fmt::span(e - now))));
                    bits.extend(l.run_id.map(|r| format!("run {r}")));
                    bits.extend(Some(l.message).filter(|m| !m.is_empty()));
                    bits.join(" · ")
                }}
            </p>
            <Show when=move || status.get() != LeaseStatus::NeedsAllow>
                <Notes place=slot.get_value() />
            </Show>
        </li>
    }
}
