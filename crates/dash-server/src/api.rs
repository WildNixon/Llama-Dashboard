//! Every path of docs/API.md except the gateway. Reads the request, asks the core, writes the answer.
use crate::{answer, gateway, guard, page};
use axum::{
    Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Path, Query, Request, State},
    http::Uri,
    middleware::{self, Next},
    response::{
        IntoResponse, Response,
        sse::{Event, KeepAlive, Sse},
    },
    routing::{any, get, post},
};
use dash_core::{
    App, No, ProfileEdit, bench::BenchAsk, holding::LeaseAsk, leases::Confirm,
    projects::DEFAULT_PROJECT, settings::SettingsAsk, tools::FitAsk, util,
};
use dash_data::store::{CallFilter, HistoryQuery};
use dash_types::{BenchChange, CallStatus, ProfileModel};
use futures_util::StreamExt;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use std::{collections::HashMap, convert::Infallible, sync::Arc};
use tokio_stream::wrappers::WatchStream;

#[derive(Clone)]
pub struct Shared {
    pub app: Arc<App>,
    pub http: reqwest::Client,
}

const MAX_TTL_S: u64 = 86_400;

type Asked = Query<HashMap<String, String>>;

pub fn router(s: Shared) -> Router {
    // Whatever changes something. All of it goes on to its end when the client leaves.
    let actions = Router::new()
        .route("/api/projects/import", post(import))
        .route("/api/server/start", post(start))
        .route("/api/server/stop", post(stop))
        .route("/api/models/load", post(load))
        .route("/api/models/unload", post(unload))
        .route("/api/models/unload-all", post(unload_all))
        .route("/api/models/settings", post(settings))
        .route("/api/models/rescan", post(rescan))
        .route("/api/profile/apply", post(apply))
        .route("/api/profile/add", post(profile_add))
        .route("/api/profile/rename", post(profile_rename))
        .route("/api/profile/delete", post(profile_delete))
        .route("/api/watched/stop", post(watched_stop))
        .route("/api/lease", post(lease_ask))
        .route("/api/lease/renew", post(lease_renew))
        .route("/api/lease/release", post(lease_release))
        .route("/api/lease/allow", post(lease_allow))
        .route("/api/lease/deny", post(lease_deny))
        .route("/api/bench/start", post(bench_start))
        .route("/api/bench/cancel", post(bench_cancel))
        .route_layer(middleware::from_fn(to_the_end));
    Router::new()
        .route("/", get(page::index))
        .route("/index.html", get(page::index))
        .route("/classic", get(page::classic))
        .route("/api/ping", get(ping))
        .route("/api/state", get(state))
        .route("/api/events", get(events))
        .route("/api/profiles", get(profiles))
        .route("/api/profile/ready", get(ready))
        .route("/api/calls", get(calls))
        .route("/api/projects", get(projects))
        .route("/api/lease", get(lease_get))
        .route("/api/runs", get(runs))
        .route("/api/runs/compare", get(compare))
        .route("/api/runs/{id}", get(run))
        .route("/api/runs/{id}/report", get(report))
        .route("/api/history", get(history))
        .route("/api/reuse", get(reuse))
        .route("/api/fit", post(fit))
        .route("/api/probe", post(probe))
        .route("/api/bench", get(bench))
        .route(
            "/gw/{project}/v1/{*rest}",
            any(gateway::forward).layer(DefaultBodyLimit::disable()),
        )
        .merge(actions)
        .fallback(other)
        .method_not_allowed_fallback(other)
        .layer(middleware::from_fn_with_state(s.clone(), guard::guard))
        .with_state(s)
}

/// The web server drops a request when its client goes away, at whatever point it is. An action cut short there would
/// leave its end undone, for example a lease that nobody ends. So it runs on a task of its own, and the request only
/// waits for it. A probe and an estimate change nothing, and rightly end with their request.
async fn to_the_end(req: Request, next: Next) -> Response {
    match tokio::spawn(next.run(req)).await {
        Ok(r) => r,
        // Answered where every fault in a request is.
        Err(e) if e.is_panic() => std::panic::resume_unwind(e.into_panic()),
        Err(_) => answer::error(503, "The dashboard is closing."),
    }
}

async fn other(uri: Uri) -> Response {
    let name = uri.path().trim_start_matches('/');
    page::find(name).unwrap_or_else(|| answer::error(404, "not found"))
}

// ---- reading requests

/// A bad request, already answered.
type Read<T> = Result<T, Box<Response>>;

fn bad(why: impl Into<String>) -> Box<Response> {
    Box::new(answer::error(400, why))
}

/// Unwraps what was read, or answers why it could not be.
macro_rules! read {
    ($e:expr) => {
        match $e {
            Ok(v) => v,
            Err(r) => return *r,
        }
    };
}

struct Body(Map<String, Value>);

impl Body {
    /// Nothing at all counts as `{}`, as the old dashboard had it.
    fn new(bytes: &Bytes) -> Read<Self> {
        if bytes.is_empty() {
            return Ok(Self(Map::new()));
        }
        match serde_json::from_slice(bytes) {
            Ok(Value::Object(m)) => Ok(Self(m)),
            _ => Err(bad("bad request body: send a JSON object")),
        }
    }

    fn text(&self, key: &str) -> Read<String> {
        match self.0.get(key).and_then(Value::as_str) {
            Some(s) if !s.is_empty() => Ok(s.into()),
            _ => Err(bad(format!("{key} is required"))),
        }
    }

    fn text_or_none(&self, key: &str) -> Read<Option<String>> {
        match self.0.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(s)) => Ok(Some(s.clone())),
            Some(_) => Err(bad(format!("{key} must be a text"))),
        }
    }

    fn number(&self, key: &str) -> Read<Option<u64>> {
        match self.0.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(v) => v
                .as_u64()
                .map(Some)
                .ok_or_else(|| bad(format!("{key} must be a whole number, 0 or more"))),
        }
    }

    fn number32(&self, key: &str) -> Read<Option<u32>> {
        self.number(key)?
            .map(|n| u32::try_from(n).map_err(|_| bad(format!("{key} is too large"))))
            .transpose()
    }

    /// `true` agrees to disturb anyone, a lease's id only that lease.
    fn confirm(&self) -> Confirm {
        match self.0.get("confirm") {
            Some(Value::Bool(true)) => Confirm::Anyone,
            Some(Value::String(id)) => Confirm::Lease(id.clone()),
            _ => Confirm::Nobody,
        }
    }

    fn list<T: DeserializeOwned>(&self, key: &str) -> Read<Option<Vec<T>>> {
        match self.0.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(v) => serde_json::from_value(v.clone())
                .map(Some)
                .map_err(|e| bad(format!("{key} is not usable: {e}"))),
        }
    }

    fn flags(&self) -> Read<std::collections::BTreeMap<String, String>> {
        let mut out = std::collections::BTreeMap::new();
        for (k, v) in self
            .0
            .get("flags")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            let text = match v {
                Value::String(s) => s.clone(),
                Value::Bool(_) | Value::Number(_) => v.to_string(),
                _ => {
                    return Err(bad(format!(
                        "flag {k} must be a text, a number or true/false"
                    )));
                }
            };
            out.insert(k.clone(), text);
        }
        Ok(out)
    }
}

/// A number from the query, or the default when it is absent.
fn asked<T: std::str::FromStr>(q: &Asked, key: &str, default: T) -> Read<T> {
    match q.get(key).filter(|s| !s.is_empty()) {
        None => Ok(default),
        Some(s) => s
            .parse()
            .map_err(|_| bad(format!("{key} is not a usable number: {s}"))),
    }
}

fn asked_text(q: &Asked, key: &str) -> Option<String> {
    q.get(key).filter(|s| !s.is_empty()).cloned()
}

fn asked_id(q: &Asked, key: &str) -> Read<Option<i64>> {
    q.get(key)
        .filter(|s| !s.is_empty())
        .map(|_| asked(q, key, 0))
        .transpose()
}

// ---- reading state

async fn ping() -> Response {
    answer::json(
        &json!({"ok": true, "app": "llama-dashboard", "version": env!("CARGO_PKG_VERSION")}),
    )
}

async fn state(State(s): State<Shared>) -> Response {
    answer::json(&*s.app.state())
}

async fn events(State(s): State<Shared>) -> Response {
    let stream = WatchStream::new(s.app.subscribe()).map(|state| {
        let text = serde_json::to_string(&*state).unwrap_or_default();
        Ok::<_, Infallible>(Event::default().event("state").data(text))
    });
    Sse::new(stream)
        .keep_alive(KeepAlive::default())
        .into_response()
}

async fn profiles(State(s): State<Shared>) -> Response {
    let (profiles, error) = s.app.projects.old_profiles();
    let active = s.app.state().profile.active.clone();
    answer::json(
        &json!({"ok": error.is_none(), "error": error, "profiles": profiles, "active": active}),
    )
}

async fn ready(State(s): State<Shared>, q: Asked) -> Response {
    let r = s.app.readiness(asked_text(&q, "name").as_deref()).await;
    match serde_json::to_value(r) {
        // The check itself worked, also when it found the profile not ready.
        Ok(Value::Object(mut m)) => {
            m.insert("ok".into(), true.into());
            answer::json(&m)
        }
        _ => answer::error(500, "internal error: the check could not be written out"),
    }
}

async fn calls(State(s): State<Shared>, q: Asked) -> Response {
    let status = match asked_text(&q, "status") {
        None => None,
        Some(t) => match serde_json::from_value::<CallStatus>(Value::String(t)) {
            Ok(v) => Some(v),
            Err(_) => {
                return answer::error(
                    400,
                    "status must be ok, rejected, error, cancelled or truncated",
                );
            }
        },
    };
    let f = CallFilter {
        // The old dashboard took any odd number for the default.
        n: q.get("n")
            .and_then(|n| n.parse::<i64>().ok())
            .map_or(200, |n| n.clamp(1, 5000)) as u32,
        project: asked_text(&q, "project"),
        model: asked_text(&q, "model"),
        status,
        run: read!(asked_id(&q, "run")),
        before: read!(asked_id(&q, "before")),
        since: None,
    };
    match s.app.db.run(move |d| d.calls(&f)).await {
        Ok(calls) => answer::json(&json!({"ok": true, "calls": calls})),
        Err(e) => answer::error(200, format!("{e:#}")),
    }
}

async fn projects(State(s): State<Shared>) -> Response {
    let all: Vec<_> = s
        .app
        .projects
        .load()
        .iter()
        .map(|l| l.project.clone())
        .collect();
    answer::json(&json!({"ok": true, "projects": all}))
}

async fn import(State(s): State<Shared>, body: Bytes) -> Response {
    read!(Body::new(&body));
    match s.app.projects.import() {
        Ok((file, n)) => {
            s.app.publish();
            answer::json(&json!({"ok": true, "file": file.display().to_string(), "profiles": n}))
        }
        Err(e) => answer::error(200, e),
    }
}

// ---- the server and its models

async fn start(State(s): State<Shared>, body: Bytes) -> Response {
    let b = read!(Body::new(&body));
    answer::from(s.app.start(b.confirm()).await)
}

async fn stop(State(s): State<Shared>, body: Bytes) -> Response {
    let b = read!(Body::new(&body));
    answer::from(s.app.stop(b.confirm()).await)
}

async fn load(State(s): State<Shared>, body: Bytes) -> Response {
    let b = read!(Body::new(&body));
    answer::from(s.app.load(read!(b.text("model")), b.confirm()).await)
}

async fn unload(State(s): State<Shared>, body: Bytes) -> Response {
    let b = read!(Body::new(&body));
    answer::from(s.app.unload(read!(b.text("model")), b.confirm()).await)
}

async fn unload_all(State(s): State<Shared>, body: Bytes) -> Response {
    let b = read!(Body::new(&body));
    answer::from(s.app.unload_all(b.confirm()).await)
}

async fn settings(State(s): State<Shared>, body: Bytes) -> Response {
    let b = read!(Body::new(&body));
    let model = read!(b.text("model"));
    // Odd values are a failed action, not a bad request, as in the old dashboard.
    let ctx = b.0.get("ctx").and_then(Value::as_u64).unwrap_or(0);
    let slots = match b.0.get("slots") {
        None | Some(Value::Null) => None,
        Some(v) if v == "auto" || v.as_u64() == Some(0) => None,
        // Out of range on purpose: the core names the range.
        Some(v) => Some(
            v.as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .unwrap_or(u32::MAX),
        ),
    };
    let reload = b.0.get("reload").and_then(Value::as_bool) != Some(false);
    answer::from(
        s.app
            .settings(SettingsAsk {
                model,
                ctx,
                slots,
                reload,
                confirm: b.confirm(),
            })
            .await,
    )
}

async fn rescan(State(s): State<Shared>, body: Bytes) -> Response {
    read!(Body::new(&body));
    answer::from(s.app.rescan().await)
}

async fn apply(State(s): State<Shared>, body: Bytes) -> Response {
    let b = read!(Body::new(&body));
    answer::from(s.app.apply(&read!(b.text("name")), &b.confirm()).await)
}

async fn profile_add(State(s): State<Shared>, body: Bytes) -> Response {
    let b = read!(Body::new(&body));
    let edit = ProfileEdit::Add {
        name: read!(b.text("name")),
        from: read!(b.text_or_none("from")),
        description: read!(b.text_or_none("description")).unwrap_or_default(),
    };
    answer::from(s.app.edit_profile(edit).await)
}

async fn profile_rename(State(s): State<Shared>, body: Bytes) -> Response {
    let b = read!(Body::new(&body));
    let edit = ProfileEdit::Rename {
        name: read!(b.text("name")),
        to: read!(b.text("to")),
    };
    answer::from(s.app.edit_profile(edit).await)
}

async fn profile_delete(State(s): State<Shared>, body: Bytes) -> Response {
    let b = read!(Body::new(&body));
    let edit = ProfileEdit::Delete {
        name: read!(b.text("name")),
    };
    answer::from(s.app.edit_profile(edit).await)
}

async fn watched_stop(State(s): State<Shared>, body: Bytes) -> Response {
    let b = read!(Body::new(&body));
    let Some(port) = b.0.get("port").and_then(Value::as_i64) else {
        return answer::error(400, "port is required");
    };
    let Ok(port) = u16::try_from(port) else {
        return answer::error(200, format!("Port {port} is not a watched port."));
    };
    answer::from(
        s.app
            .stop_watched(port)
            .await
            .map(|already| json!({"ok": true, "already": already}))
            .map_err(No::Fail),
    )
}

// ---- leases

fn lease_answer(r: Result<dash_types::Lease, No>) -> Response {
    answer::from(r.map(|l| json!({"ok": true, "lease": l})))
}

async fn lease_ask(State(s): State<Shared>, body: Bytes) -> Response {
    let b = read!(Body::new(&body));
    let ttl_s = read!(b.number("ttl_s")).unwrap_or(600);
    // More is a mistake, most likely milliseconds, and would keep the card for days when the program dies.
    if ttl_s > MAX_TTL_S {
        return *bad(format!(
            "ttl_s is in seconds and at most {MAX_TTL_S}, which is one day. Ask for less and renew the lease while you need it."
        ));
    }
    let ask = LeaseAsk {
        project: read!(b.text("project")),
        profile: read!(b.text("profile")),
        ttl_s,
        wait: b.0.get("wait").and_then(Value::as_bool) != Some(false),
        name: read!(b.text_or_none("name")).unwrap_or_default(),
    };
    lease_answer(s.app.lease(ask).await)
}

async fn lease_get(State(s): State<Shared>, q: Asked) -> Response {
    let Some(id) = asked_text(&q, "id") else {
        return answer::error(400, "id is required");
    };
    lease_answer(s.app.lease_by_id(&id))
}

async fn lease_renew(State(s): State<Shared>, body: Bytes) -> Response {
    lease_answer(s.app.renew(&read!(read!(Body::new(&body)).text("id"))))
}

async fn lease_release(State(s): State<Shared>, body: Bytes) -> Response {
    lease_answer(s.app.release(&read!(read!(Body::new(&body)).text("id"))))
}

async fn lease_allow(State(s): State<Shared>, body: Bytes) -> Response {
    lease_answer(s.app.allow(&read!(read!(Body::new(&body)).text("id"))))
}

async fn lease_deny(State(s): State<Shared>, body: Bytes) -> Response {
    lease_answer(s.app.deny(&read!(read!(Body::new(&body)).text("id"))))
}

// ---- runs and history

async fn runs(State(s): State<Shared>, q: Asked) -> Response {
    let project = asked_text(&q, "project");
    let n = read!(asked(&q, "n", 50u32)).max(1);
    match s.app.db.run(move |d| d.runs(project.as_deref(), n)).await {
        Ok(runs) => answer::json(&json!({"ok": true, "runs": runs})),
        Err(e) => answer::error(200, format!("{e:#}")),
    }
}

fn run_id(text: &str) -> Read<i64> {
    text.parse()
        .map_err(|_| Box::new(answer::error(404, format!("There is no run {text}."))))
}

async fn run(State(s): State<Shared>, Path(id): Path<String>) -> Response {
    answer::from(
        s.app
            .run_by_id(read!(run_id(&id)))
            .await
            .map(|r| json!({"ok": true, "run": r})),
    )
}

async fn report(State(s): State<Shared>, Path(id): Path<String>) -> Response {
    match s.app.report(read!(run_id(&id))).await {
        Ok(html) => page::html(html),
        Err(n) => answer::no(n),
    }
}

async fn compare(State(s): State<Shared>, q: Asked) -> Response {
    let (Some(a), Some(b)) = (read!(asked_id(&q, "a")), read!(asked_id(&q, "b"))) else {
        return answer::error(400, "a and b are required: the ids of two runs");
    };
    for id in [a, b] {
        if let Err(n) = s.app.run_by_id(id).await {
            return answer::no(n);
        }
    }
    match s.app.db.run(move |d| d.compare(a, b)).await {
        Ok(c) => answer::json(&c),
        Err(e) => answer::error(200, format!("{e:#}")),
    }
}

async fn history(State(s): State<Shared>, q: Asked) -> Response {
    let Some(metric) = asked_text(&q, "metric") else {
        return answer::json(&s.app.live_history());
    };
    let to = read!(asked(&q, "to", util::now()));
    let h = HistoryQuery {
        metric,
        from: read!(asked(&q, "from", to - 3600.0)),
        to,
        model: asked_text(&q, "model"),
        run: read!(asked_id(&q, "run")),
        points: read!(asked(&q, "points", 300u32)).clamp(1, 5000),
    };
    if !(h.from.is_finite() && h.to.is_finite() && h.from < h.to) {
        return answer::error(400, "from must be before to, both in unix seconds");
    }
    match s.app.db.run(move |d| d.history(&h)).await {
        Ok(h) => answer::json(&h),
        Err(e) => answer::error(400, format!("{e:#}")),
    }
}

async fn reuse(State(s): State<Shared>, q: Asked) -> Response {
    let days = read!(asked(&q, "days", 7.0f64));
    if !(days > 0.0 && days.is_finite()) {
        return answer::error(400, "days must be more than 0");
    }
    answer::from(s.app.reuse(asked_text(&q, "project"), days).await)
}

// ---- tools

async fn fit(State(s): State<Shared>, body: Bytes) -> Response {
    let b = read!(Body::new(&body));
    let ask = match read!(b.text_or_none("profile")) {
        Some(p) => FitAsk::Profile(p),
        None => FitAsk::Model(ProfileModel {
            id: read!(
                b.text("model")
                    .map_err(|_| bad("model or profile is required"))
            ),
            ctx: read!(b.number("ctx")),
            slots: read!(b.number32("slots")).filter(|n| *n > 0),
            flags: read!(b.flags()),
            ..ProfileModel::default()
        }),
    };
    match s.app.fit(ask).await {
        Ok(f) => answer::json(&f),
        Err(n) => answer::no(n),
    }
}

async fn probe(State(s): State<Shared>, body: Bytes) -> Response {
    let b = read!(Body::new(&body));
    let (model, prompt) = (read!(b.text("model")), read!(b.text("prompt")));
    let n = read!(b.number32("n_predict")).unwrap_or(64).clamp(1, 2048);
    let top = read!(b.number32("top")).unwrap_or(10).clamp(1, 100);
    match s.app.probe(&model, &prompt, n, top).await {
        Ok(p) => answer::json(&p),
        Err(n) => answer::no(n),
    }
}

async fn bench_start(State(s): State<Shared>, body: Bytes) -> Response {
    let b = read!(Body::new(&body));
    let ask = BenchAsk {
        project: read!(b.text_or_none("project")).unwrap_or_else(|| DEFAULT_PROJECT.into()),
        profile: read!(b.text("profile")),
        model: read!(b.text("model")),
        tests: read!(b.list::<BenchChange>("tests")),
        prompt: read!(b.text_or_none("prompt")).filter(|p| !p.is_empty()),
        n_predict: read!(b.number32("n_predict")).unwrap_or(200),
        repeats: read!(b.number32("repeats")).unwrap_or(3),
        confirm: b.confirm(),
    };
    answer::from(
        s.app
            .bench_start(ask)
            .await
            .map(|b| json!({"ok": true, "bench": b})),
    )
}

async fn bench(State(s): State<Shared>) -> Response {
    answer::json(&json!({"ok": true, "bench": s.app.bench_last()}))
}

async fn bench_cancel(State(s): State<Shared>, body: Bytes) -> Response {
    read!(Body::new(&body));
    answer::from(s.app.bench_cancel().map(|()| json!({"ok": true})))
}
