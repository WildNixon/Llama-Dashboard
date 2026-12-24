//! The page of llama-dash. It holds no truth of its own: everything shown comes from `/api/`, with its age.
#![recursion_limit = "256"]
mod app;
mod calls;
mod chart;
mod fmt;
mod live;
mod log;
mod models;
mod net;
mod overview;
mod parts;
mod perf;
mod profile;
mod projects;
mod queue;
mod room;
mod scale;
mod still;
mod tools;
mod top;
mod words;

use app::*;
use leptos::prelude::*;

fn main() {
    if let Some(boot) = document().get_element_by_id("boot") {
        boot.remove();
    }
    mount_to_body(Page);
}

#[component]
fn Page() -> impl IntoView {
    let app = App::new();
    provide_context(app);
    app.follow();
    top::follow_title();
    still::keep_still(app);
    let on_hash = window_event_listener(leptos::ev::hashchange, move |_| {
        let view = Screen::from_hash(&hash_now());
        if app.view.get_untracked() != view {
            app.view.set(view);
            if let Some(w) = web_sys::window() {
                w.scroll_to_with_x_and_y(0.0, 0.0);
            }
        }
    });
    on_cleanup(move || on_hash.remove());
    let aged = app.is_aged();
    let lost = Memo::new(move |_| aged.get() || matches!(app.link.get(), Link::Down(_)));
    let seen = Memo::new(move |_| app.state.with(|s| s.as_ref().is_some_and(|s| s.ready)));
    view! {
        <top::Top />
        <main id=move || format!("view-{}", app.view.get().id()) class="wrap" class:aged=move || lost.get() data-view=move || app.view.get().id()>
            {move || {
                if !seen.get() {
                    return view! { <p class="dim">"Waiting for the first reading…"</p> }.into_any();
                }
                let view = match app.view.get() {
                    Screen::Overview => view! { <overview::Overview /> }.into_any(),
                    Screen::Models => view! { <models::Models /> }.into_any(),
                    Screen::Performance => view! { <perf::Performance /> }.into_any(),
                    Screen::Projects => view! { <projects::Projects /> }.into_any(),
                    Screen::Tools => view! { <tools::Tools /> }.into_any(),
                    Screen::Log => view! { <log::Log /> }.into_any(),
                };
                view! { <top::Advice />{view} }.into_any()
            }}
        </main>
        <parts::Confirm />
    }
}
