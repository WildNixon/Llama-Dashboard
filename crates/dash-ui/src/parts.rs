//! Pieces used by every view.
use crate::{app::*, words::Badge};
use leptos::{html, prelude::*};
use wasm_bindgen::JsCast;

/// A button that sends an action. It stays focusable while it cannot be used, so that keyboard focus is not lost
/// each time an action starts, and so that pressing it can say why.
#[component]
pub fn Act(
    #[prop(into)] act: Signal<&'static str>,
    #[prop(into, optional)] id: Signal<Option<String>>,
    #[prop(into)] place: Signal<String>,
    #[prop(into)] label: Signal<String>,
    /// Why it cannot be used now.
    #[prop(into, optional)]
    blocked: Signal<Option<String>>,
    #[prop(optional)] class: &'static str,
    #[prop(into, optional)] title: String,
    /// What a screen reader hears when the label alone does not name the item.
    #[prop(into, optional)]
    about: Signal<Option<String>>,
    #[prop(into)] run: Callback<()>,
) -> impl IntoView {
    let app = app();
    let busy = Memo::new(move |_| place.with(|s| app.is_busy(s)));
    let why = Memo::new(move |_| {
        if matches!(app.link.get(), Link::Down(_)) {
            return Some("The dashboard is not answering.".to_owned());
        }
        blocked.get()
    });
    let off = Memo::new(move |_| busy.get() || why.with(Option::is_some));
    view! {
        <button
            type="button"
            class=class
            data-act=move || act.get()
            data-id=move || id.get()
            aria-disabled=move || off.get().to_string()
            aria-busy=move || busy.get().to_string()
            aria-label=move || about.get().map(|a| format!("{} {a}", label.get()))
            title=move || why.get().unwrap_or_else(|| title.clone())
            on:click=move |_| {
                if busy.get_untracked() {
                    return;
                }
                match why.get_untracked() {
                    Some(why) => app.note(&place.get_untracked(), false, why),
                    None => run.run(()),
                }
            }
        >
            {move || label.get()}
        </button>
    }
}

/// What the actions of one slot answered. Placed beside their buttons.
#[component]
pub fn Notes(#[prop(into)] place: Signal<String>) -> impl IntoView {
    let app = app();
    let note = Memo::new(move |_| place.with(|s| app.notes.with(|n| n.get(s).cloned())));
    move || {
        note.get().map(|n| {
            view! {
                <div class="note" class:error=n.error role=if n.error { "alert" } else { "status" }>
                    <span>{n.text}</span>
                    <button type="button" class="plain" data-act="dismiss" on:click=move |_| app.clear(&place.get_untracked())>
                        "Dismiss"
                    </button>
                </div>
            }
        })
    }
}

/// A state in words. Old readings are put in the past tense.
#[component]
pub fn Pill(#[prop(into)] badge: Signal<Badge>) -> impl IntoView {
    let aged = app().is_aged();
    view! {
        <span class=move || format!("pill {}", badge.with(|b| b.0))>
            <span class="dot" aria-hidden="true"></span>
            <span>{move || { if aged.get() { format!("was {}", badge.get().1) } else { badge.get().1 } }}</span>
        </span>
    }
}

#[component]
pub fn Bar(#[prop(into)] share: Signal<f64>, #[prop(into)] label: String) -> impl IntoView {
    let pct = Memo::new(move |_| (share.get() * 100.0).clamp(0.0, 100.0).round());
    view! {
        <span class="bar" class:hot=move || { pct.get() > 90.0 } role="img" aria-label=move || format!("{label} {}%", pct.get())>
            <i style:width=move || format!("{}%", pct.get())></i>
        </span>
    }
}

/// The one dialog of the page: "this disturbs somebody, go ahead?"
#[component]
pub fn Confirm() -> impl IntoView {
    let app = app();
    let node = NodeRef::<html::Dialog>::new();
    let cancel = NodeRef::<html::Button>::new();
    let front = Memo::new(move |_| {
        app.asks
            .with(|a| a.front().map(|a| (a.serial, a.sentence.clone())))
    });
    Effect::new(move |_| {
        let Some(dialog) = node.get() else { return };
        if front.with(Option::is_some) {
            // showModal makes the rest of the page inert, and close gives focus back to where it was.
            if !dialog.open() {
                let _ = dialog.show_modal();
            }
            if let Some(b) = cancel.get_untracked() {
                let _ = b.focus();
            }
        } else if dialog.open() {
            dialog.close();
        }
    });
    // Tab at either end would otherwise go to the browser's own buttons.
    let wrap = move |e: leptos::ev::KeyboardEvent| {
        if e.key() != "Tab" {
            return;
        }
        let Some(dialog) = node.get_untracked() else {
            return;
        };
        let active = document().active_element();
        let end = if e.shift_key() {
            "button:first-of-type"
        } else {
            "button:last-of-type"
        };
        let other = if e.shift_key() {
            "button:last-of-type"
        } else {
            "button:first-of-type"
        };
        let find = |s: &str| dialog.query_selector(s).ok().flatten();
        if active.is_some()
            && active == find(end)
            && let Some(target) =
                find(other).and_then(|t| t.dyn_into::<web_sys::HtmlElement>().ok())
        {
            e.prevent_default();
            let _ = target.focus();
        }
    };
    view! {
        <dialog
            node_ref=node
            aria-labelledby="confirm-title"
            aria-describedby="confirm-text"
            // Escape closes the dialog by itself. A close that nobody answered means no.
            on:close=move |_| {
                let shut = node.get_untracked().is_some_and(|d| !d.open());
                if shut && front.with_untracked(Option::is_some) {
                    app.answer(false);
                }
            }
            on:keydown=wrap
        >
            <h2 id="confirm-title">"Go ahead?"</h2>
            <p id="confirm-text">{move || front.get().map(|f| f.1)}</p>
            <div class="row end">
                <button type="button" data-act="cancel" node_ref=cancel on:click=move |_| app.answer(false)>
                    "Cancel"
                </button>
                <button type="button" class="danger" data-act="confirm" on:click=move |_| app.answer(true)>
                    "Go ahead"
                </button>
            </div>
        </dialog>
    }
}

/// A labelled number or text box bound to a form signal.
#[component]
pub fn Field(
    label: &'static str,
    value: RwSignal<String>,
    name: &'static str,
    #[prop(optional)] number: bool,
    #[prop(optional)] list: &'static str,
    #[prop(optional)] placeholder: &'static str,
) -> impl IntoView {
    view! {
        <label>
            <span>{label}</span>
            <input
                name=name
                data-field=name
                type="text"
                inputmode=if number { "numeric" } else { "text" }
                class:number=number
                autocomplete="off"
                list=(!list.is_empty()).then_some(list)
                placeholder=placeholder
                prop:value=move || value.get()
                on:input=move |e| value.set(event_target_value(&e))
            />
        </label>
    }
}

/// A select whose options may change under it. The choice is kept as long as it exists.
#[component]
pub fn Choice(
    label: &'static str,
    name: &'static str,
    value: RwSignal<String>,
    /// (value, words)
    #[prop(into)]
    options: Signal<Vec<(String, String)>>,
) -> impl IntoView {
    // The browser shows the first option when nothing matches. The form must mean what the box shows.
    Effect::new(move |_| {
        let first = options.with(|o| {
            let known = value.with(|v| o.iter().any(|o| o.0 == *v));
            if known {
                None
            } else {
                o.first().map(|o| o.0.clone())
            }
        });
        if let Some(first) = first {
            value.set(first);
        }
    });
    view! {
        <label>
            <span>{label}</span>
            <select name=name data-field=name on:change=move |e| value.set(event_target_value(&e))>
                <For each=move || options.get() key=|o| o.clone() let:option>
                    <option value=option.0.clone() prop:selected={
                        let mine = option.0.clone();
                        move || value.with(|v| *v == mine)
                    }>{option.1.clone()}</option>
                </For>
            </select>
        </label>
    }
}

/// Loading, failed or empty, in words. Shown in place of a list that has nothing yet.
#[component]
pub fn Fetching<T: Send + Sync + 'static>(from: Fetched<T>) -> impl IntoView {
    view! {
        {move || from.error.get().map(|e| view! { <div class="note error" role="alert"><span>{e}</span></div> })}
        {move || {
            (from.loading.get() && from.data.with(Option::is_none)).then(|| view! { <p class="dim">"Loading…"</p> })
        }}
    }
}
