//! Nothing may slip in under the pointer. The page changes by itself, so what lies at one place can be another
//! thing a moment later. The view is kept where it is when something appears above it, and a button that has only
//! just come to where another one was takes no click.
use crate::app::{App, now_ms, sleep};
use leptos::{prelude::*, task::spawn_local};
use std::{cell::RefCell, rc::Rc};
use wasm_bindgen::{JsCast, closure::Closure};
use web_sys::{DomRect, Element, MouseEvent, MutationObserver, MutationObserverInit};

/// A second click this soon after the first, at the same spot, was meant for what the first one hit.
const AGAIN_MS: f64 = 700.0;
/// Where another button was less than this ago, the user may still be aiming at that one.
const LEFT_MS: f64 = 400.0;
/// The pointer and the keys have rested for so long that nobody is aiming at anything.
const RESTING_MS: f64 = 4000.0;

#[derive(Clone, Copy, PartialEq, Debug)]
struct Place {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

impl Place {
    fn of(r: &DomRect) -> Self {
        Self {
            x: r.x(),
            y: r.y(),
            w: r.width(),
            h: r.height(),
        }
    }

    /// Less than a quarter of a button's height is no other place. Numbers that change their width do that much.
    fn is_near(&self, o: &Self) -> bool {
        (self.x - o.x).abs() <= 16.0 && (self.y - o.y).abs() <= 8.0
    }

    fn holds(&self, x: f64, y: f64) -> bool {
        (self.x..self.x + self.w).contains(&x) && (self.y..self.y + self.h).contains(&y)
    }

    fn up(self, by: f64) -> Self {
        Self {
            y: self.y - by,
            ..self
        }
    }
}

#[derive(Clone)]
struct Known {
    button: Element,
    what: String,
    at: Place,
}

impl Known {
    fn of(button: Element) -> Self {
        let of = |name| button.get_attribute(name).unwrap_or_default();
        let what = match of("data-act") {
            act if act.is_empty() => String::new(),
            act => format!("{act} {}", of("data-id")),
        };
        let at = Place::of(&button.get_bounding_client_rect());
        Self { button, what, at }
    }

    /// The same to the user: it does the same to the same thing, even if it was made anew.
    fn is_same(&self, o: &Self) -> bool {
        self.what == o.what && (!self.what.is_empty() || self.button == o.button)
    }
}

/// What a click hit: when, where, and which button.
struct Hit {
    time: f64,
    x: f64,
    y: f64,
    button: Known,
}

struct Still {
    view: String,
    buttons: Vec<Known>,
    /// Where buttons were until a moment ago, and until when.
    left: Vec<(Known, f64)>,
    scroll: f64,
    anchor: Option<(Element, f64)>,
    last: Option<Hit>,
    /// When the pointer moved or a key was pressed, and when something was typed or pressed.
    aimed: f64,
    acted: f64,
    /// Scrolled this far from the top to keep the view in place. Undone once nobody is aiming.
    owed: Option<f64>,
    /// Kept empty at the top, for what went away there. Given back at the same time.
    room: f64,
    /// The last click was on a notice.
    put_away: bool,
    /// The notice above the view that has been in sight.
    seen: String,
}

fn scroll_y() -> f64 {
    window().scroll_y().unwrap_or_default()
}

fn all(selector: &str) -> Vec<Element> {
    let Ok(list) = document().query_selector_all(selector) else {
        return vec![];
    };
    (0..list.length())
        .filter_map(|i| list.get(i)?.dyn_into().ok())
        .collect()
}

fn one(selector: &str) -> Option<Element> {
    document().query_selector(selector).ok().flatten()
}

impl Default for Still {
    fn default() -> Self {
        Self {
            view: String::new(),
            buttons: vec![],
            left: vec![],
            scroll: 0.0,
            anchor: None,
            last: None,
            aimed: f64::MIN,
            acted: f64::MIN,
            owed: None,
            room: 0.0,
            put_away: false,
            seen: String::new(),
        }
    }
}

impl Still {
    /// After each change of the page, before it is painted.
    fn changed(&mut self) {
        let now = now_ms();
        let view = one("main").map(|m| m.id()).unwrap_or_default();
        let same = view == self.view;
        self.view = view;
        if same {
            self.hold(now);
        } else if self.room > 0.0 {
            self.set_room(0.0);
        }
        self.look(now, same);
    }

    /// Scrolls by as much as the content below was moved.
    fn hold(&mut self, now: f64) {
        let Some((anchor, was)) = self.anchor.as_ref().filter(|a| a.0.is_connected()) else {
            return;
        };
        let scroll = scroll_y();
        let shift = anchor.get_bounding_client_rect().y() - (was - (scroll - self.scroll));
        let at_top = scroll < 1.0;
        // Whoever looks at the top and is not aiming should see what has come. What the user does moves things rightly.
        if shift.abs() < 1.0
            || (at_top && now - self.aimed > RESTING_MS && self.room == 0.0 && !engaged())
            // Who puts a notice away wants its room back.
            || (shift < 0.0 && self.put_away && now - self.acted < 2000.0)
            || (!at_top && self.owed.is_none() && now - self.acted < 1000.0)
        {
            return;
        }
        // What comes takes the room that was kept, if there is any.
        let taken = shift.clamp(0.0, self.room);
        window().scroll_by_with_x_and_y(0.0, shift - taken);
        let scrolled = scroll_y() - scroll;
        // The scroll that is seen next is this one, not the user's.
        self.scroll += scrolled;
        // The page cannot be scrolled up beyond its top: what went away leaves its room there.
        self.set_room(self.room - taken + (scrolled - shift).max(0.0) * f64::from(shift < 0.0));
        if at_top || self.owed.is_some() {
            self.owed = Some(scroll_y()).filter(|y| *y >= 1.0);
        }
    }

    /// Keeps this much empty at the top of the view.
    fn set_room(&mut self, room: f64) {
        self.room = room;
        if let Some(main) = one("main").and_then(|m| m.dyn_into::<web_sys::HtmlElement>().ok()) {
            let _ = main.style().set_property("--room", &format!("{room}px"));
        }
    }

    /// Notes where each button is, and what was there before.
    fn look(&mut self, now: f64, same_view: bool) {
        let scroll = scroll_y();
        let scrolled = scroll - self.scroll;
        let before = std::mem::take(&mut self.buttons);
        self.buttons = all("button").into_iter().map(Known::of).collect();
        // The user has chosen another model or profile, and this button now stands for that one.
        let chosen = now - self.acted < 1000.0;
        // Before the pointer has been on the page, nobody has aimed at anything.
        let same_view = same_view && self.aimed > f64::MIN;
        self.left.retain(|l| same_view && now - l.1 < LEFT_MS);
        for k in before.into_iter().filter(|k| same_view && k.at.w > 0.0) {
            // What stays in the window while it scrolls has not moved either.
            let stays = |n: &Known| {
                (n.is_same(&k) || (chosen && n.button == k.button))
                    && (n.at.is_near(&k.at) || n.at.is_near(&k.at.up(scrolled)))
            };
            if !self.buttons.iter().any(stays) {
                let at = k.at.up(scrolled);
                self.left.push((Known { at, ..k }, now));
            }
        }
        self.scroll = scroll;
        self.anchor = anchor(scroll);
    }

    /// Whether the notice above the view is new and out of sight.
    fn misses_one(&mut self) -> bool {
        let Some(notice) = one("#advice") else {
            self.seen.clear();
            return false;
        };
        let id = notice.get_attribute("data-id").unwrap_or_default();
        if notice.get_bounding_client_rect().bottom() > under_header() + 20.0 {
            self.seen = id;
            return false;
        }
        self.seen != id
    }

    /// Whether this click may have been meant for something else.
    fn refuses(&mut self, e: &MouseEvent) -> bool {
        let now = now_ms();
        self.acted = now;
        let target = e.target().and_then(|t| t.dyn_into::<Element>().ok());
        let notice = |t: &Element| t.closest("#advice, .alerts, .note").ok().flatten();
        self.put_away = target.as_ref().is_some_and(|t| notice(t).is_some());
        let button = target.and_then(|t| t.closest("button").ok().flatten());
        // Keys and screen readers press what has the focus, wherever it is.
        let Some(button) = button.filter(|_| e.detail() > 0) else {
            return false;
        };
        let (x, y) = (f64::from(e.client_x()), f64::from(e.client_y()));
        let button = Known::of(button);
        let second = self.last.as_ref().is_some_and(|l| {
            let near = (l.x - x).abs() <= 10.0 && (l.y - y).abs() <= 10.0;
            near && now - l.time < AGAIN_MS && !l.button.is_same(&button)
        });
        let mut left = self.left.iter().filter(|l| now - l.1 < LEFT_MS);
        let refused = second || left.any(|(k, _)| k.at.holds(x, y) && !k.is_same(&button));
        if !refused {
            self.last = Some(Hit {
                time: now,
                x,
                y,
                button,
            });
        }
        refused
    }

    /// Goes back to the top once nobody is aiming, so that what has come is seen.
    fn rest(&mut self) {
        if self
            .owed
            .is_some_and(|owed| (scroll_y() - owed).abs() > 1.0)
        {
            self.owed = None; // the user has scrolled since
        }
        // The header tells of what has come. Nobody who is busy with something is taken away from it.
        if self.owed.is_some() && engaged() {
            self.owed = None;
        }
        let owes = self.owed.is_some() || self.room > 0.0;
        if owes && !engaged() && now_ms() - self.aimed > RESTING_MS {
            let room = self.room;
            self.set_room(0.0);
            if self.owed.take().is_some() {
                window().scroll_to_with_x_and_y(0.0, 0.0);
            } else {
                window().scroll_by_with_x_and_y(0.0, -room);
            }
            // No scroll of the user's: the buttons went elsewhere.
            self.scroll = scroll_y();
            self.look(now_ms(), true);
        }
    }
}

/// Typing, reading marked text or answering a question.
fn engaged() -> bool {
    let field = document()
        .active_element()
        .is_some_and(|e| matches!(e.tag_name().as_str(), "INPUT" | "TEXTAREA" | "SELECT"));
    let marked = || {
        let s = window().get_selection().ok().flatten();
        s.is_some_and(|s| !s.is_collapsed())
    };
    field || marked() || one("dialog[open]").is_some()
}

/// How far down the header reaches into the window.
fn under_header() -> f64 {
    one(".alerts").map_or(0.0, |a| a.get_bounding_client_rect().bottom().max(0.0))
}

/// What must not move: the view itself at the top of the page, further down the first thing that begins in sight.
fn anchor(scroll: f64) -> Option<(Element, f64)> {
    let with_place = |e: Element| {
        let r = e.get_bounding_client_rect();
        (r.height() > 0.0).then(|| (e, r.y()))
    };
    if scroll >= 1.0 {
        let top = under_header();
        let mut seen = all("main :is(section, article, tr, li)").into_iter();
        if let Some(found) = seen.find_map(|e| with_place(e).filter(|p| p.1 >= top)) {
            return Some(found);
        }
    }
    all("main > :not(#advice)").into_iter().find_map(with_place)
}

/// Starts watching. Once, for the whole page.
pub fn keep_still(app: App) {
    let still = Rc::new(RefCell::new(Still::default()));
    let on = |name: &str, f: Closure<dyn FnMut(web_sys::Event)>| {
        // First of all listeners, so that a refused click reaches none of them.
        let _ = document().add_event_listener_with_callback_and_bool(
            name,
            f.as_ref().unchecked_ref(),
            true,
        );
        f.forget();
    };
    let s = still.clone();
    on(
        "click",
        Closure::new(move |e: web_sys::Event| {
            let refused = e
                .dyn_ref::<MouseEvent>()
                .is_some_and(|e| s.borrow_mut().refuses(e));
            if refused {
                e.prevent_default();
                e.stop_immediate_propagation();
            }
        }),
    );
    let s = still.clone();
    on(
        "keydown",
        Closure::new(move |e: web_sys::Event| {
            let now = now_ms();
            let mut s = s.borrow_mut();
            (s.aimed, s.acted) = (now, now);
            // A key held down presses a button once, not ten times a second.
            let held = e
                .dyn_ref::<web_sys::KeyboardEvent>()
                .is_some_and(|k| k.repeat() && (k.key() == "Enter" || k.key() == " "));
            let button = e.target().and_then(|t| t.dyn_into::<Element>().ok());
            if held && button.is_some_and(|b| b.tag_name() == "BUTTON") {
                e.prevent_default();
            }
        }),
    );
    let s = still.clone();
    on(
        "change",
        Closure::new(move |_| s.borrow_mut().acted = now_ms()),
    );
    let s = still.clone();
    on(
        "pointermove",
        Closure::new(move |_| s.borrow_mut().aimed = now_ms()),
    );
    let tell = move |s: &mut Still| {
        let missed = s.misses_one();
        if app.missed.get_untracked() != missed {
            app.missed.set(missed);
        }
    };
    let s = still.clone();
    on("scroll", Closure::new(move |_| tell(&mut s.borrow_mut())));
    let s = still.clone();
    let seen = Closure::<dyn FnMut()>::new(move || {
        let mut s = s.borrow_mut();
        s.changed();
        tell(&mut s);
    });
    if let (Ok(o), Some(body)) = (
        MutationObserver::new(seen.as_ref().unchecked_ref()),
        document().body(),
    ) {
        let what = MutationObserverInit::new();
        what.set_child_list(true);
        what.set_subtree(true);
        what.set_character_data(true);
        what.set_attributes(true);
        let _ = o.observe_with_options(&body, &what);
    }
    seen.forget();
    spawn_local(async move {
        loop {
            sleep(1000).await;
            still.borrow_mut().rest();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_are_told_apart() {
        let at = |x, y| Place {
            x,
            y,
            w: 80.0,
            h: 34.0,
        };
        assert!(at(0.0, 100.0).is_near(&at(10.0, 106.0)));
        assert!(!at(0.0, 100.0).is_near(&at(0.0, 120.0)));
        assert!(at(0.0, 100.0).holds(79.0, 133.0));
        assert!(!at(0.0, 100.0).holds(80.0, 110.0));
        assert_eq!(at(0.0, 100.0).up(40.0), at(0.0, 60.0));
    }
}
