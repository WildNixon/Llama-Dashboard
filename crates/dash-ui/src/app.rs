//! What every part of the page shares: the last reading, how old it is, and the actions in progress.
use crate::net;
use dash_types::{Lease, LeaseStatus, Model, Readiness, State};
use futures_channel::oneshot;
use leptos::{prelude::*, task::spawn_local};
use serde_json::{Value, json};
use std::{
    cell::Cell,
    collections::{HashMap, HashSet, VecDeque},
    rc::Rc,
    sync::Arc,
};
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use web_sys::{EventSource, MessageEvent};

/// Readings come every second. Past this many seconds they are shown as old.
pub const OLD_AFTER_S: f64 = 5.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Screen {
    Overview,
    Models,
    Performance,
    Projects,
    Tools,
    Log,
}

impl Screen {
    pub const ALL: [(Screen, &str, &str); 6] = [
        (Screen::Overview, "overview", "Overview"),
        (Screen::Models, "models", "Models"),
        (Screen::Performance, "performance", "Performance"),
        (Screen::Projects, "projects", "Projects"),
        (Screen::Tools, "tools", "Tools"),
        (Screen::Log, "log", "Log"),
    ];

    /// `calls` and `history` are older addresses that people may have kept.
    pub fn from_hash(hash: &str) -> Screen {
        match hash.trim_start_matches('#') {
            "calls" | "history" => Screen::Performance,
            name => Self::ALL
                .iter()
                .find(|v| v.1 == name)
                .map_or(Screen::Overview, |v| v.0),
        }
    }

    pub fn id(self) -> &'static str {
        Self::ALL
            .iter()
            .find(|v| v.0 == self)
            .map_or("overview", |v| v.1)
    }
}

#[derive(Clone, PartialEq)]
pub enum Link {
    Connecting,
    Up,
    /// Why, in words.
    Down(String),
}

/// What an action answered, shown beside its button.
#[derive(Clone, PartialEq)]
pub struct Note {
    pub error: bool,
    pub text: String,
    serial: u64,
}

/// A 409 waiting for the user. The dialog shows the first and answers through `reply`.
#[derive(Clone)]
pub struct Ask {
    pub serial: u64,
    pub sentence: String,
    reply: Arc<std::sync::Mutex<Option<oneshot::Sender<bool>>>>,
}

/// Form contents live here, so that neither an update nor a change of view loses what was typed.
#[derive(Clone, Copy)]
pub struct Forms {
    /// Model in the settings panel; "*" for the defaults.
    pub editing: RwSignal<Option<String>>,
    /// Set when a press opens the settings, so that coming back to the panel does not pull focus to it.
    pub just_opened: RwSignal<bool>,
    /// Settings changed and not yet saved, by model: context and slots as typed.
    pub drafts: RwSignal<HashMap<String, (String, String)>>,
    pub model_search: RwSignal<String>,
    /// `all`, `loaded` or `vision`.
    pub model_filter: RwSignal<&'static str>,
    /// The model of the performance view. Empty for all of them, None before anything was chosen.
    pub perf_model: RwSignal<Option<String>>,
    /// `5min`, `15min`, a number of hours, or `run:<id>`.
    pub range: RwSignal<String>,
    pub log_search: RwSignal<String>,
    /// `all`, `bad`, `load` or `req`.
    pub log_filter: RwSignal<&'static str>,
    pub follow: RwSignal<bool>,
    /// Models whose notice about waiting requests was dismissed, with the number of queues seen then.
    pub advice_hidden: RwSignal<HashMap<String, u32>>,
    pub profile: RwSignal<String>,
    pub fit_ctx: RwSignal<String>,
    pub fit_slots: RwSignal<String>,
    /// The model and the profile that every tool works on.
    pub tool_model: RwSignal<String>,
    pub tool_profile: RwSignal<String>,
    pub probe_prompt: RwSignal<String>,
    pub probe_n: RwSignal<String>,
    pub probe_top: RwSignal<String>,
    pub bench_tests: RwSignal<String>,
    pub bench_prompt: RwSignal<String>,
    pub bench_n: RwSignal<String>,
    pub bench_repeats: RwSignal<String>,
}

impl Forms {
    fn new() -> Self {
        let text = |s: &str| RwSignal::new(s.to_owned());
        Self {
            editing: RwSignal::new(None),
            just_opened: RwSignal::new(false),
            drafts: RwSignal::default(),
            model_search: text(""),
            model_filter: RwSignal::new("all"),
            perf_model: RwSignal::new(None),
            range: text("15min"),
            log_search: text(""),
            log_filter: RwSignal::new("all"),
            follow: RwSignal::new(true),
            advice_hidden: RwSignal::default(),
            profile: text(""),
            fit_ctx: text(""),
            fit_slots: text(""),
            tool_model: text(""),
            tool_profile: text(""),
            probe_prompt: text(""),
            probe_n: text("64"),
            probe_top: text("10"),
            bench_tests: text(""),
            bench_prompt: text(""),
            bench_n: text("200"),
            bench_repeats: text("3"),
        }
    }
}

#[derive(Clone, Copy)]
pub struct App {
    pub state: RwSignal<Option<Arc<State>>>,
    pub link: RwSignal<Link>,
    pub now: RwSignal<f64>,
    /// Age of the reading in seconds, once it is too old to pass for a live one.
    pub aged: Memo<Option<u64>>,
    pub is_aged: Memo<bool>,
    pub view: RwSignal<Screen>,
    pub busy: RwSignal<HashSet<String>>,
    pub notes: RwSignal<HashMap<String, Note>>,
    pub asks: RwSignal<VecDeque<Ask>>,
    /// The answer to the last Check pressed here; the state's own copy may be a reading behind.
    pub checked: RwSignal<Option<Readiness>>,
    /// Each with what it is about.
    pub fits: RwSignal<HashMap<String, (String, dash_types::Fit)>>,
    pub probe: RwSignal<Option<dash_types::Probe>>,
    /// Chart colour of each model, given at first sight and kept, so a filter never recolours a line.
    pub colours: RwSignal<Vec<String>>,
    pub forms: Forms,
    /// A notice above the view is new and out of sight.
    pub missed: RwSignal<bool>,
    serial: StoredValue<u64>,
    /// How many states have come.
    heard: StoredValue<u64>,
}

pub fn app() -> App {
    expect_context()
}

/// The one that holds the card, then those that wait.
pub fn leases(s: &State) -> impl Iterator<Item = &Lease> {
    s.lease.holder.iter().chain(&s.lease.queue)
}

pub fn unix_now() -> f64 {
    js_sys::Date::now() / 1000.0
}

type Done = Box<dyn FnOnce(&Value) -> Option<String>>;

impl App {
    pub fn new() -> Self {
        let state = RwSignal::new(None::<Arc<State>>);
        let now = RwSignal::new(unix_now());
        let aged = Memo::new(move |_| {
            let read = state.with(|s| s.as_ref().map(|s| s.time))?;
            let age = now.get() - read;
            (age > OLD_AFTER_S).then_some(age as u64)
        });
        Self {
            state,
            link: RwSignal::new(Link::Connecting),
            now,
            aged,
            is_aged: Memo::new(move |_| aged.get().is_some()),
            view: RwSignal::new(Screen::from_hash(&hash_now())),
            busy: RwSignal::default(),
            notes: RwSignal::default(),
            asks: RwSignal::default(),
            checked: RwSignal::new(None),
            fits: RwSignal::default(),
            probe: RwSignal::new(None),
            colours: RwSignal::default(),
            forms: Forms::new(),
            missed: RwSignal::new(false),
            serial: StoredValue::new(0),
            heard: StoredValue::new(0),
        }
    }

    fn next(self) -> u64 {
        self.serial.update_value(|n| *n += 1);
        self.serial.get_value()
    }

    /// One part of the state. Whatever depends on it runs again only when that part changes.
    pub fn pick<T: PartialEq + Send + Sync + 'static>(
        self,
        f: impl Fn(&State) -> T + Send + Sync + 'static,
    ) -> Memo<T> {
        // Boxed, so that a memo is compiled once for each kind of answer and not for each question.
        let f: Box<dyn Fn(&State) -> T + Send + Sync> = Box::new(f);
        Memo::new(move |_| {
            self.state.with(|s| match s {
                Some(s) => f(s),
                None => f(&State::default()),
            })
        })
    }

    /// One model, as last read.
    pub fn model(self, id: &str) -> Memo<Model> {
        let id = id.to_owned();
        self.pick(move |s| {
            let found = s.models.iter().find(|m| m.id == id);
            found.cloned().unwrap_or_default()
        })
    }

    /// Opens the settings panel for a model, or for the defaults ("*").
    pub fn settings(self, id: &str) {
        self.forms.just_opened.set(true);
        self.forms.editing.set(Some(id.to_owned()));
        if self.view.get_untracked() != Screen::Models {
            let _ = window().location().set_hash(Screen::Models.id());
        }
    }

    pub fn waiting_allow(self) -> Memo<Vec<Lease>> {
        self.pick(|s| {
            leases(s)
                .filter(|l| l.status == LeaseStatus::NeedsAllow)
                .cloned()
                .collect()
        })
    }

    pub fn is_busy(self, slot: &str) -> bool {
        self.busy.with(|b| b.contains(slot))
    }

    /// Locks the buttons of a slot while its action runs.
    pub fn lock(self, slot: &str, on: bool) {
        self.busy.update(|b| {
            if on {
                b.insert(slot.to_owned());
            } else {
                b.remove(slot);
            }
        });
    }

    pub fn clear(self, slot: &str) {
        if self.notes.with_untracked(|n| n.contains_key(slot)) {
            self.notes.update(|n| {
                n.remove(slot);
            });
        }
    }

    pub fn note(self, slot: &str, error: bool, text: impl Into<String>) {
        let (serial, key) = (self.next(), slot.to_owned());
        let note = Note {
            error,
            text: text.into(),
            serial,
        };
        self.notes.update(|n| {
            n.insert(key.clone(), note);
        });
        if !error {
            // Good news goes away by itself. An error stays until it is dismissed or the action works.
            set_timeout(
                move || {
                    if self
                        .notes
                        .with_untracked(|n| n.get(&key).is_some_and(|n| n.serial == serial))
                    {
                        self.clear(&key);
                    }
                },
                std::time::Duration::from_secs(10),
            );
        }
    }

    /// Sends one action. `slot` locks its buttons and is where the answer appears. `done` turns a good answer
    /// into a line for the user, if there is something to say.
    pub fn press(
        self,
        slot: &str,
        path: &str,
        body: Value,
        done: impl FnOnce(&Value) -> Option<String> + 'static,
    ) {
        self.press_boxed(slot, path, body, Box::new(done));
    }

    // Apart, so that it is compiled once and not for each button.
    fn press_boxed(self, slot: &str, path: &str, body: Value, done: Done) {
        if self.busy.with_untracked(|b| b.contains(slot)) {
            return;
        }
        let (slot, path) = (slot.to_owned(), path.to_owned());
        self.clear(&slot);
        self.lock(&slot, true);
        spawn_local(async move {
            let answer = self.send(&path, body).await;
            self.lock(&slot, false);
            match answer {
                Ok(Some(value)) if value.get("ok").and_then(Value::as_bool) == Some(true) => {
                    if let Some(text) = done(&value) {
                        self.note(&slot, false, text);
                    }
                }
                Ok(Some(value)) => self.note(&slot, true, refusal(&value)),
                Ok(None) => {}
                Err(e) => self.note(&slot, true, e),
            }
            self.refresh().await;
        });
    }

    /// `None` when the user said no to disturbing another project.
    async fn send(self, path: &str, mut body: Value) -> Result<Option<Value>, String> {
        loop {
            let value = net::post(path, &body).await?;
            let asks = value.get("needs_confirm").and_then(Value::as_bool) == Some(true);
            // The lease that the question names. A yes ends that one only, so another holder is a new question.
            let holder = value.get("holder").filter(|h| h.is_string());
            let yes = holder.cloned().unwrap_or(json!(true));
            if !asks || body.get("confirm") == Some(&yes) {
                return Ok(Some(value));
            }
            let sentence = value
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("Another project is using the card.");
            if !self.ask(sentence).await {
                return Ok(None);
            }
            body["confirm"] = yes;
        }
    }

    async fn ask(self, sentence: &str) -> bool {
        let (reply, answer) = oneshot::channel();
        let reply = Arc::new(std::sync::Mutex::new(Some(reply)));
        let ask = Ask {
            serial: self.next(),
            sentence: sentence.to_owned(),
            reply,
        };
        self.asks.update(|a| a.push_back(ask));
        answer.await.unwrap_or(false)
    }

    pub fn answer(self, yes: bool) {
        let Some(ask) = self.asks.try_update(|a| a.pop_front()).flatten() else {
            return;
        };
        if let Some(reply) = ask.reply.lock().ok().and_then(|mut r| r.take()) {
            let _ = reply.send(yes);
        }
    }

    pub async fn refresh(self) {
        let before = self.heard.get_value();
        match net::get::<State>("/api/state", 4000).await {
            // An event may have come in the meantime, with a newer state than this answer.
            Ok(state) => {
                let newer = self.heard.get_value() != before
                    && self
                        .state
                        .with_untracked(|s| s.as_ref().is_some_and(|s| s.time > state.time));
                if newer {
                    self.link.set(Link::Up);
                } else {
                    self.receive(state);
                }
            }
            Err(e) => self.link.set(Link::Down(e)),
        }
    }

    fn receive(self, state: State) {
        self.now.set(unix_now());
        if self.link.with_untracked(|l| *l != Link::Up) {
            self.link.set(Link::Up);
        }
        self.heard.update_value(|n| *n += 1);
        // For a moment after its start the program has read nothing yet. What was known stays, and gets old.
        let known = self
            .state
            .with_untracked(|s| s.as_ref().is_some_and(|s| s.ready));
        if state.ready || !known {
            self.state.set(Some(Arc::new(state)));
        }
    }

    /// Follows the live stream. Whenever it is silent, asks for the state instead, once a second.
    pub fn follow(self) {
        let heard = Rc::new(Cell::new(0.0_f64));
        let asking = Rc::new(Cell::new(false));
        spawn_local(async move {
            let mut stream: Option<EventSource> = None;
            let mut opened = f64::MIN;
            loop {
                let now = js_sys::Date::now();
                self.now.set(now / 1000.0);
                let closed = stream
                    .as_ref()
                    .is_none_or(|s| s.ready_state() == EventSource::CLOSED);
                // The browser reopens a dropped stream, but gives up for good after an error answer.
                if closed && now - opened > 5000.0 {
                    opened = now;
                    stream = self.open(heard.clone());
                }
                if now - heard.get() > 2500.0 && !asking.replace(true) {
                    let asking = asking.clone();
                    spawn_local(async move {
                        self.refresh().await;
                        asking.set(false);
                    });
                }
                sleep(1000).await;
            }
        });
    }

    fn open(self, heard: Rc<Cell<f64>>) -> Option<EventSource> {
        let stream = EventSource::new("/api/events").ok()?;
        let on_state = Closure::<dyn Fn(MessageEvent)>::new(move |e: MessageEvent| {
            let text = e.data().as_string().unwrap_or_default();
            // An event that cannot be read leaves `heard` alone, so polling takes over and names the reason.
            if let Ok(state) = serde_json::from_str::<State>(&text) {
                heard.set(js_sys::Date::now());
                self.receive(state);
            }
        });
        stream
            .add_event_listener_with_callback("state", on_state.as_ref().unchecked_ref())
            .ok()?;
        on_state.forget(); // one per reopened stream, seconds apart at most
        Some(stream)
    }
}

fn refusal(value: &Value) -> String {
    let mut text = value
        .get("error")
        .and_then(Value::as_str)
        .unwrap_or("The dashboard refused, without giving a reason. The Log tab may show it.")
        .to_owned();
    if let Some(log) = value.get("log").and_then(Value::as_array) {
        for line in log
            .iter()
            .skip(log.len().saturating_sub(6))
            .filter_map(Value::as_str)
        {
            text.push('\n');
            text.push_str(line);
        }
    }
    text
}

/// Milliseconds since the page was opened. Unlike the time of day, nothing sets it back.
pub fn now_ms() -> f64 {
    window().performance().map_or(0.0, |p| p.now())
}

pub async fn sleep(ms: i32) {
    let promise = js_sys::Promise::new(&mut |resolve, _| {
        let _ = window().set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, ms);
    });
    let _: Result<JsValue, JsValue> = wasm_bindgen_futures::JsFuture::from(promise).await;
}

/// Gives the keyboard to the first element that fits.
pub fn focus_on(selector: &str) {
    let found = document().query_selector(selector).ok().flatten();
    if let Some(e) = found.and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok()) {
        let _ = e.focus();
    }
}

pub fn hash_now() -> String {
    window().location().hash().unwrap_or_default()
}

/// The answer to a GET that follows its address: a new address, or a change of what `again` reads, asks again.
/// `again` must `get` what it follows: a memo that is only tracked may never be worked out, and then never changes.
/// The last good answer stays up meanwhile.
pub struct Fetched<T: Send + Sync + 'static> {
    pub data: RwSignal<Option<T>>,
    pub error: RwSignal<Option<String>>,
    pub loading: RwSignal<bool>,
}

// By hand: a derive would ask that the answer itself can be copied.
impl<T: Send + Sync + 'static> Clone for Fetched<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T: Send + Sync + 'static> Copy for Fetched<T> {}

/// A question without its moment: the last hour is the same question a minute later.
fn subject(path: &str) -> String {
    let part = |name: &str| {
        let at = path.split(['?', '&']).find_map(|p| p.strip_prefix(name));
        at.and_then(|v| v.parse::<f64>().ok())
    };
    let (from, to) = (part("from="), part("to="));
    let rest = path.split(['?', '&']);
    let mut rest: Vec<_> = rest
        .filter(|p| !p.starts_with("from=") && !p.starts_with("to="))
        .map(str::to_owned)
        .collect();
    rest.extend(to.zip(from).map(|(to, from)| format!("{:.0}", to - from)));
    rest.join("&")
}

pub fn fetched<T>(
    path: impl Fn() -> Option<String> + Send + Sync + 'static,
    again: impl Fn() + Send + Sync + 'static,
) -> Fetched<T>
where
    T: serde::de::DeserializeOwned + Send + Sync + 'static,
{
    let out = Fetched {
        data: RwSignal::new(None),
        error: RwSignal::new(None),
        loading: RwSignal::new(false),
    };
    let put = move |text: Option<(&str, &str)>| {
        let new = text.map(|(path, text)| net::read(path, text)).transpose()?;
        out.data.try_set(new);
        Ok(())
    };
    ask_and_put(
        Memo::new(move |_| path()),
        Box::new(again),
        Arc::new(put),
        (out.error, out.loading),
    );
    out
}

/// Reads an answer (its path and text) into its place, or empties that.
type Put = Arc<dyn Fn(Option<(&str, &str)>) -> Result<(), String> + Send + Sync>;

/// The part of `fetched` that does not depend on what is fetched.
fn ask_and_put(
    path: Memo<Option<String>>,
    again: Box<dyn Fn() + Send + Sync>,
    put: Put,
    (error, loading): (RwSignal<Option<String>>, RwSignal<bool>),
) {
    let latest = StoredValue::new(0_u64);
    // The question under way, and whether it was asked again meanwhile.
    let under_way = StoredValue::new((None::<String>, false));
    let shown = StoredValue::new(String::new());
    let retry = RwSignal::new(0_u64);
    Effect::new(move |_| {
        again();
        retry.track();
        let Some(path) = path.get() else { return };
        // A slow answer is waited for: thrown away for the next one, none would ever be seen.
        if under_way.with_value(|u| u.0.as_ref() == Some(&path)) {
            under_way.update_value(|u| u.1 = true);
            return;
        }
        under_way.set_value((Some(path.clone()), false));
        latest.update_value(|n| *n += 1);
        let mine = latest.get_value();
        loading.set(true);
        let put = put.clone();
        spawn_local(async move {
            let answer = net::text(&path, 20_000).await;
            // The view may have closed, or a newer question may be out.
            if latest.try_get_value() != Some(mine) {
                return;
            }
            loading.try_set(false);
            let again = under_way.try_update_value(|u| std::mem::take(u).1);
            let read = answer.and_then(|text| put(Some((&path, &text))));
            let failed = read.is_err();
            match read {
                Ok(()) => {
                    shown.try_set_value(subject(&path));
                    error.try_set(None);
                }
                Err(e) => {
                    // What was shown for another question must not stand under this one.
                    if shown.try_get_value() != Some(subject(&path)) {
                        let _ = put(None);
                    }
                    error.try_set(Some(e));
                }
            }
            if failed {
                sleep(5000).await;
            }
            if (failed || again == Some(true)) && latest.try_get_value() == Some(mine) {
                retry.try_update(|n| *n += 1);
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_is_the_same_a_minute_later() {
        let q = |from: u32, to: u32, m: &str| {
            subject(&format!(
                "/api/history?metric={m}&from={from}&to={to}&points=300"
            ))
        };
        assert_eq!(q(0, 600, "tps"), q(60, 660, "tps"));
        assert_ne!(q(0, 600, "tps"), q(0, 900, "tps"));
        assert_ne!(q(0, 600, "tps"), q(0, 600, "vram"));
    }
}
