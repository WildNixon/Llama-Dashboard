//! Pieces used by every view.
use crate::{
    app::*,
    words::{self, Badge},
};
use leptos::{html, prelude::*};
use wasm_bindgen::JsCast;

/// How long a button that has just changed its meaning takes no click: a second one was meant for the first.
const SETTLE_MS: u64 = 700;

/// True for a moment after `what` has become something else. None is for "not known yet".
fn settling<T: PartialEq + Send + Sync + 'static>(
    what: impl Fn() -> Option<T> + Send + Sync + 'static,
) -> RwSignal<bool> {
    let on = RwSignal::new(false);
    let turn = StoredValue::new(0_u64);
    Effect::new(move |before: Option<Option<T>>| {
        let now = what();
        if before.flatten().is_some_and(|b| Some(b) != now) {
            turn.update_value(|t| *t += 1);
            let mine = turn.get_value();
            on.set(true);
            set_timeout(
                move || {
                    if turn.try_get_value() == Some(mine) {
                        on.set(false);
                    }
                },
                std::time::Duration::from_millis(SETTLE_MS),
            );
        }
        now
    });
    on
}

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
    #[prop(into, optional)] class: Signal<String>,
    #[prop(into, optional)] title: String,
    /// What a screen reader hears when the label alone does not name the item.
    #[prop(into, optional)]
    about: Signal<Option<String>>,
    /// For a button that shows a choice: is it the chosen one?
    #[prop(into, optional)]
    pressed: Signal<Option<bool>>,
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
    // Stop is where Start was, and Load where Unload was.
    let new = settling(move || app.state.with(Option::is_some).then(|| act.get()));
    let off = Memo::new(move |_| busy.get() || new.get() || why.with(Option::is_some));
    view! {
        <button
            type="button"
            class=move || class.get()
            data-act=move || act.get()
            data-id=move || id.get()
            aria-disabled=move || off.get().to_string()
            aria-busy=move || busy.get().to_string()
            aria-pressed=move || pressed.get().map(|p| p.to_string())
            aria-label=move || about.get().map(|a| format!("{} {a}", label.get()))
            title=move || why.get().unwrap_or_else(|| title.clone())
            on:click=move |_| {
                if busy.get_untracked() || new.get_untracked() {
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
                <div class="note beside" class:error=n.error role=if n.error { "alert" } else { "status" }>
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
pub fn Status(#[prop(into)] badge: Signal<Badge>) -> impl IntoView {
    let aged = app().is_aged;
    view! {
        <span class="status">
            <span class=move || format!("dot {}", badge.with(|b| b.0)) aria-hidden="true"></span>
            <span>{move || badge.with(|b| if aged.get() { words::past(&b.1) } else { b.1.clone() })}</span>
        </span>
    }
}

/// The same for something that is over, and so cannot get old.
pub fn status(badge: Badge) -> impl IntoView {
    view! { <span class="status"><span class=format!("dot {}", badge.0) aria-hidden="true"></span><span>{badge.1}</span></span> }
}

/// A bar cut into parts: percent and class of each. What is left over stays empty.
pub fn bar(parts: Vec<(f64, &'static str)>, label: String) -> impl IntoView {
    view! {
        <span class="bar" role="img" aria-label=label>
            {parts.into_iter().map(|(share, look)| view! {
                <i class=look style:width=format!("{:.2}%", share.clamp(0.0, 100.0))></i>
            }).collect_view()}
        </span>
    }
}

pub fn share(part: f64, whole: f64) -> f64 {
    if whole > 0.0 {
        100.0 * part / whole
    } else {
        0.0
    }
}

pub fn swatch(look: &'static str, words: impl IntoView) -> impl IntoView {
    view! { <span><i class=format!("sw {look}")></i>{words}</span> }
}

/// The boxes of a search field and its label.
#[component]
pub fn Search(
    label: &'static str,
    name: &'static str,
    placeholder: &'static str,
    value: RwSignal<String>,
) -> impl IntoView {
    view! {
        <label class="field fill">
            <span>{label}</span>
            <input name=name data-field=name type="search" autocomplete="off" placeholder=placeholder
                prop:value=move || value.get()
                on:input=move |e| value.set(event_target_value(&e)) />
        </label>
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
    // A second click on "Go ahead" must not answer the next question, unread.
    let said = RwSignal::new(0_u64);
    let quiet = settling(move || Some(said.get()));
    let go = move |_| {
        if !quiet.get_untracked() {
            said.update(|n| *n += 1);
            app.answer(true);
        }
    };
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
                <button type="button" class="danger" data-act="confirm"
                    aria-disabled=move || quiet.get().to_string() on:click=go>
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
        <label class="field">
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

/// The options of a `Choice`: value and words.
pub fn options<const N: usize>(all: [(&str, &str); N]) -> Vec<(String, String)> {
    all.map(|(v, words)| (v.to_owned(), words.to_owned()))
        .to_vec()
}

/// A part for each name. It stays the same one for as long as the name is there.
pub fn each(
    names: Memo<Vec<String>>,
    part: impl Fn(String) -> AnyView + Send + Sync + 'static,
) -> AnyView {
    fn parts(names: Memo<Vec<String>>, part: Callback<(String,), AnyView>) -> AnyView {
        view! { <For each=move || names.get() key=String::clone let:name>{part.run((name,))}</For> }
            .into_any()
    }
    parts(names, Callback::new(move |(name,)| part(name)))
}

pub fn failed(why: String) -> impl IntoView {
    view! { <div class="note error" role="alert"><span>{why}</span></div> }
}

/// The options, and what was chosen when it is missing from them.
pub fn with_chosen(
    options: Signal<Vec<(String, String)>>,
    value: RwSignal<String>,
) -> Vec<(String, String)> {
    let mut all = options.get();
    value.with(|v| {
        if !v.is_empty() && all.iter().all(|o| o.0 != *v) {
            all.push((v.clone(), format!("{v} (not there now)")));
        }
    });
    all
}

/// What goes into a select: each option, and which of them is chosen.
pub fn options_of(shown: Memo<Vec<(String, String)>>, value: RwSignal<String>) -> impl IntoView {
    view! {
        <For each=move || shown.get() key=|o| o.clone() let:option>
            <option value=option.0.clone() prop:selected={
                let mine = option.0.clone();
                move || value.with(|v| *v == mine)
            }>{option.1.clone()}</option>
        </For>
    }
}

/// A select whose options may change under it. The choice is the user's: when it is missing for a while, the box says so.
#[component]
pub fn Choice(
    label: &'static str,
    name: &'static str,
    value: RwSignal<String>,
    /// (value, words)
    #[prop(into)]
    options: Signal<Vec<(String, String)>>,
    /// The label is only said, not shown.
    #[prop(optional)]
    bare: bool,
) -> impl IntoView {
    // Only a form that holds nothing yet starts with the first option.
    Effect::new(move |_| {
        let first = options.with(|o| {
            let start = value.with(String::is_empty) && o.iter().all(|o| !o.0.is_empty());
            o.first().filter(|_| start).map(|o| o.0.clone())
        });
        if let Some(first) = first {
            value.set(first);
        }
    });
    let shown = Memo::new(move |_| with_chosen(options, value));
    view! {
        <label class="field">
            <span class:hidden=bare>{label}</span>
            <select name=name data-field=name on:change=move |e| value.set(event_target_value(&e))>
                {options_of(shown, value)}
            </select>
        </label>
    }
}

/// Loading, failed or empty, in words. Shown in place of a list that has nothing yet.
#[component]
pub fn Fetching<T: Send + Sync + 'static>(from: Fetched<T>) -> impl IntoView {
    view! {
        {move || from.error.get().map(failed)}
        {move || {
            (from.loading.get() && from.data.with(Option::is_none)).then(|| view! { <p class="dim">"Loading…"</p> })
        }}
    }
}
