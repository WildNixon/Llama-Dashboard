//! Fit, probe, projects, import and the speed test.
use dash_test::*;
use futures_util::future::join_all;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

/// The page asks for an estimate at every change of a setting.
#[tokio::test]
async fn estimates_do_not_pile_up() {
    let d = Dash::new(json!({})).await;
    d.fake(json!({"fit_ms": 400}));
    let ask = |model, ctx| {
        let body = json!({"model": model, "ctx": ctx, "slots": 1});
        d.post("/api/fit", body)
    };
    let begun = Instant::now();
    let asked = (1..=12u64).map(|i| async move {
        // The last one comes clearly last: a timer on Windows ticks only every 15 ms or so.
        let at = if i == 12 { 300 } else { i * 15 };
        tokio::time::sleep(Duration::from_millis(at)).await;
        ask(A, i * 1024).await.1
    });
    let answers = join_all(asked).await;
    // The one that came first, which was already at it, and the last. The first few may overtake each other.
    let good: Vec<usize> = (0..12).filter(|i| answers[*i]["ok"] == true).collect();
    assert!(matches!(good[..], [0..=4, 11]), "{good:?} {answers:?}");
    assert_eq!(answers[11]["models"][0]["context_mib"], 384.0);
    let why = answers[8]["error"].as_str().unwrap();
    assert!(why.contains("newer"), "{why}");
    let took = begun.elapsed().as_millis();
    assert!((800..1800).contains(&took), "{took} ms");

    // Known by now, for as long as the file stays the same.
    let begun = Instant::now();
    let first = (good[0] as u64 + 1) * 1024;
    for ctx in [first, 12288, first, 12288] {
        assert_eq!(ask(A, ctx).await.1["ok"], true);
    }
    let took = begun.elapsed().as_millis();
    assert!(took < 300, "{took} ms");
    std::fs::write(d.path(&format!("models/{A}.gguf")), vec![0u8; 5 << 20]).unwrap();
    assert_eq!(ask(A, 1024).await.1["models"][0]["model_mib"], 5.0);

    // Other models wait, and are answered.
    let begun = Instant::now();
    let (b, c) = tokio::join!(ask(B, 2048), ask(C, 2048));
    assert_eq!((&b.1["ok"], &c.1["ok"]), (&json!(true), &json!(true)));
    assert!(begun.elapsed().as_millis() >= 800);
}

#[tokio::test]
async fn fit_and_probe() {
    let d = Dash::new(json!({})).await;
    d.project("one", "", "");
    let f = d
        .act("/api/fit", json!({"model": A, "ctx": 4096, "slots": 1}))
        .await;
    let m = &f["models"][0];
    assert_eq!(
        (&m["id"], &m["context_mib"]),
        (&json!(A), &json!(128.0)),
        "{f}"
    );
    assert!(f["verdict"].is_string());
    let f = d.act("/api/fit", json!({"profile": "small"})).await;
    assert_eq!(f["models"].as_array().unwrap().len(), 2);
    // The part that reads images counts too. C's is made 3 MiB here.
    std::fs::write(d.path("models/mmproj-x.gguf"), vec![0u8; 3 << 20]).unwrap();
    let f = d
        .act("/api/fit", json!({"model": C, "ctx": 4096, "slots": 1}))
        .await;
    assert_eq!(f["models"][0]["model_mib"], 4.0, "{f}");
    d.fails("/api/fit", json!({"model": "nope"}), "models.ini")
        .await;
    assert_eq!(d.post("/api/fit", json!({})).await.0, 400);

    let ask = json!({"model": A, "prompt": "one two three", "n_predict": 6, "top": 5});
    d.fails("/api/probe", ask.clone(), "not running").await;
    d.act("/api/server/start", json!({})).await;
    d.fails("/api/probe", ask.clone(), "not loaded").await;
    assert_eq!(
        d.model(A).await["status"],
        "unloaded",
        "a probe loaded a model"
    );
    d.load(A).await;
    let p = d.act("/api/probe", ask).await;
    let tokens = p["tokens"].as_array().unwrap();
    assert_eq!(tokens.len(), 6, "{p}");
    assert!(
        tokens
            .iter()
            .all(|t| t["alternatives"].as_array().unwrap().len() <= 5
                && t["entropy"].as_f64() >= Some(0.0))
    );
}

#[tokio::test]
async fn projects_change_without_a_restart() {
    let d = Dash::new(json!({})).await;
    d.project("one", "", "");
    let projects = async || d.ok("/api/projects").await["projects"].clone();
    assert!(find(&projects().await, "id", "one")["error"].is_null());
    d.write("projects/one.toml", "name = [broken");
    let p = projects().await;
    assert!(find(&p, "id", "one")["error"].is_string());
    assert_eq!(
        find(&p, "id", "default")["profiles"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    d.project("one", "", "");
    d.act("/api/projects/import", json!({})).await;
    assert!(d.path("projects/imported.toml").is_file());
    let before = d.read("projects/imported.toml");
    d.fails("/api/projects/import", json!({}), "").await;
    assert_eq!(d.read("projects/imported.toml"), before);
}

#[tokio::test]
async fn a_slow_or_silent_model_is_not_ready() {
    let d = Dash::new(json!({})).await;
    d.project("one", "", "");
    let toml = d
        .read("projects/one.toml")
        .replace("slots = 1", "slots = 1, min_tps = 100");
    d.write("projects/one.toml", &toml);
    d.fake(json!({"gen_tps": 20}));
    let r = d
        .fails("/api/profile/apply", json!({"name": "one/p"}), "")
        .await;
    assert!(
        r["error"].to_string().contains("tokens per second") && r["record"]["ready"] == false,
        "{r}"
    );
    d.fake(json!({"no_output": [A]}));
    d.fails("/api/profile/apply", json!({"name": "one/p"}), A)
        .await;
    let ready = d.ok("/api/profile/ready").await;
    assert_eq!(ready["ready"], false);
    d.fake(json!({}));
    assert_eq!(
        d.act("/api/profile/apply", json!({"name": "one/p"})).await["record"]["ready"],
        true
    );
}

/// Two projects may both have a profile `p`. The answers say whose it is.
#[tokio::test]
async fn profiles_of_one_name_are_told_apart() {
    let d = Dash::new(json!({})).await;
    d.project("one", "", "");
    d.project("two", "", "");
    let toml = d.read("projects/two.toml");
    d.write(
        "projects/two.toml",
        &toml.replace("role = \"writer\"", "role = \"grader\""),
    );
    d.fake(json!({"load_ms": 600}));
    let setup = d.act("/api/profile/apply", json!({"name": "one/p"}));
    let seen = d.state_where("whose profile is being set up", 8, |s| {
        s["profile"]["applying"] == "p"
    });
    let (_, s) = tokio::join!(setup, seen);
    assert_eq!(s["profile"]["applying_project"], "one");
    let s = d.state().await;
    let whose = |v: &Value| (v["profile"].clone(), v["project"].clone());
    let is = |project: &str| (json!("p"), json!(project));
    assert_eq!(s["profile"]["active_project"], "one");
    assert!(s["profile"]["applying_project"].is_null());
    assert_eq!(whose(&s["profile"]["check"]), is("one"));

    let two = d.ok("/api/profile/ready?name=two/p").await;
    assert_eq!((whose(&two), &two["ready"]), (is("two"), &json!(false)));
    assert_eq!(two["models"][0]["role"], "grader");
    let why = two["problems"].to_string();
    assert!(why.contains("project one"), "{why}");
    // The bare name means the one that is set up, and so does no name at all.
    for path in ["/api/profile/ready?name=p", "/api/profile/ready"] {
        let one = d.ok(path).await;
        assert_eq!((whose(&one), &one["ready"]), (is("one"), &json!(true)));
        assert_eq!(one["models"][0]["role"], "writer");
    }
}

async fn bench_is(d: &Dash, status: &str) -> Value {
    d.until(&format!("the speed test is {status}"), 50, async || {
        d.ok("/api/bench").await["bench"]["status"] == status
    })
    .await;
    d.ok("/api/bench").await["bench"].clone()
}

fn bench(more: Value) -> Value {
    let mut b =
        json!({"profile": "small", "model": A, "n_predict": 20, "repeats": 1, "prompt": "a b c"});
    b.as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    b
}

#[tokio::test]
async fn a_speed_test_puts_everything_back() {
    let mut d = Dash::new(json!({})).await;
    assert!(d.ok("/api/bench").await["bench"].is_null());
    d.act("/api/profile/apply", json!({"name": "small2"})).await;
    let files = (d.read("models.ini"), d.read("profiles.json"));
    assert_eq!(
        d.post("/api/bench/start", bench(json!({}))).await.0,
        409,
        "it takes the card from a setup"
    );
    d.act("/api/bench/start", bench(json!({"confirm": true})))
        .await;
    d.fails(
        "/api/bench/start",
        bench(json!({"confirm": true})),
        "already running",
    )
    .await;
    d.fails("/api/models/load", json!({"model": B}), "speed test")
        .await;
    let b = bench_is(&d, "done").await;
    let results = b["results"].as_array().unwrap();
    assert_eq!(
        (results.len() as u64, &b["done"]),
        (b["total"].as_u64().unwrap(), &b["total"])
    );
    assert!(
        results.len() == 5
            && results[0]["change"].is_null()
            && !b["advice"].as_str().unwrap().is_empty(),
        "{b}"
    );
    assert!(
        results
            .iter()
            .all(|r| r["tps"].as_f64() > Some(10.0) && r["error"].is_null()),
        "{b}"
    );
    let s = d.state().await;
    assert_eq!(
        (&s["profile"]["active"], &s["server"]["phase"]),
        (&json!("small2"), &json!("running"))
    );
    assert_eq!(
        (d.slots(A).await, d.model(C).await["status"].clone()),
        (vec![8192], json!("loaded"))
    );
    assert_eq!(
        (d.read("models.ini"), d.read("profiles.json")),
        files,
        "a speed test wrote a setting"
    );
    assert_eq!(d.ok("/api/profile/ready").await["ready"], true);

    // Cancelled halfway.
    d.act("/api/bench/start", bench(json!({"confirm": true})))
        .await;
    d.until("one is measured", 30, async || {
        d.ok("/api/bench").await["bench"]["done"].as_u64() >= Some(1)
    })
    .await;
    d.act("/api/bench/cancel", json!({})).await;
    bench_is(&d, "cancelled").await;
    assert_eq!(
        (d.slots(A).await, &d.state().await["profile"]["active"]),
        (vec![8192], &json!("small2"))
    );
    d.fails("/api/bench/cancel", json!({}), "No speed test")
        .await;

    // The dashboard dies in the middle of one.
    d.act("/api/bench/start", bench(json!({"confirm": true})))
        .await;
    d.state_where("a change is being measured", 30, |s| {
        let step = s["server"]["step"].as_str().unwrap_or_default();
        step.starts_with("Measuring") && !step.contains("as it is")
    })
    .await;
    d.relaunch().await;
    d.state_where("the original setup is back", 20, |s| {
        s["profile"]["active"] == "small2"
            && s["server"]["phase"] == "running"
            && s["server"]["step"] == ""
            && find(&s["models"], "id", C)["status"] == "loaded"
    })
    .await;
    assert_eq!(d.slots(A).await, [8192]);
}

#[tokio::test]
async fn a_speed_test_from_a_stopped_server_leaves_it_stopped() {
    let d = Dash::new(json!({})).await;
    d.fails(
        "/api/bench/start",
        bench(json!({"model": C})),
        "has no model",
    )
    .await;
    let tests = json!({"tests": [{"setting": "ctx", "value": "2048"}]});
    d.act("/api/bench/start", bench(tests)).await;
    let b = bench_is(&d, "done").await;
    assert_eq!(b["results"].as_array().unwrap().len(), 2);
    assert_eq!(d.state().await["server"]["phase"], "stopped");
}

/// Five results also when the profile has some of the settings already or leaves the context open.
#[tokio::test]
async fn a_speed_test_leaves_no_setting_out() {
    let d = Dash::new(json!({})).await;
    d.write(
        "projects/one.toml",
        &format!(
            "name = \"one\"\n[profile.p]\nmodels = [{{ id = \"{A}\", slots = 2 }}]\nflags = {{ spec-type = \"ngram-mod\" }}\n"
        ),
    );
    d.act(
        "/api/bench/start",
        bench(json!({"project": "one", "profile": "p"})),
    )
    .await;
    let b = bench_is(&d, "done").await;
    let told: Vec<(String, bool)> = b["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            let name = r["change"]["setting"].as_str().unwrap_or("-").to_string();
            assert_ne!(r["tps"].is_null(), r["error"].is_null(), "{r}");
            (name, r["error"].is_null())
        })
        .collect();
    let want = [
        ("-", true),
        ("ctx", true),
        ("cache-type", true),
        ("spec-type", false),
        ("slots", false),
    ];
    assert_eq!(told, want.map(|(n, ok)| (n.to_string(), ok)), "{b}");
    // models.ini gives this model 8,192 tokens.
    assert_eq!(b["results"][1]["change"]["value"], "6144");
    assert_eq!((&b["total"], &b["done"]), (&json!(5), &json!(5)));

    // Nothing loads: the test fails, and the result says why.
    d.fake(json!({"fail_load": [A]}));
    d.act("/api/bench/start", bench(json!({}))).await;
    let b = bench_is(&d, "failed").await;
    assert!(b["results"][0]["error"].is_string(), "{b}");
}

/// A change that wins comes with the text that keeps it, and the next setup starts llama-server with that.
#[tokio::test]
async fn the_advice_of_a_speed_test_can_be_pasted() {
    let d = Dash::new(json!({})).await;
    d.project("one", "", "");
    d.act(
        "/api/bench/start",
        bench(json!({"project": "one", "profile": "p"})),
    )
    .await;
    // Only the compressed cache is fast.
    let mut fast = false;
    d.until("the speed test is done", 50, async || {
        let b = d.ok("/api/bench").await["bench"].clone();
        let now = b["step"].to_string().contains("cache-type");
        if now != fast {
            fast = now;
            d.fake(json!({"gen_tps": if now { 900 } else { 200 }}));
        }
        b["status"] == "done"
    })
    .await;
    let b = d.ok("/api/bench").await["bench"].clone();
    assert_eq!(b["recommended"]["setting"], "cache-type", "{b}");
    let keep = b["keep"].as_str().unwrap();
    assert_eq!(
        keep,
        "flags = { cache-type-k = \"q8_0\", cache-type-v = \"q8_0\" }"
    );
    let place = b["keep_where"].as_str().unwrap();
    assert!(
        place.contains("projects/one.toml") && place.contains("after its id"),
        "{place}"
    );
    let id = format!("id = \"{A}\"");
    let toml = d.read("projects/one.toml");
    d.write(
        "projects/one.toml",
        &toml.replace(&id, &format!("{id}, {keep}")),
    );
    d.act("/api/profile/apply", json!({"name": "one/p"})).await;
    let preset = d.read("logs/profile-one-p.ini");
    assert!(
        preset.contains("cache-type-k = q8_0")
            && preset.contains("cache-type-v = q8_0")
            && !preset.contains("cache-type ="),
        "{preset}"
    );
}

/// Cancel at any moment counts, and what was set up before is there again when the test says it is over.
#[tokio::test]
async fn a_speed_test_can_be_cancelled_from_its_first_moment() {
    let d = Dash::new(json!({})).await;
    d.act("/api/profile/apply", json!({"name": "small2"})).await;
    for wait in [0, 0, 5, 5, 50, 80, 110, 140, 170, 500] {
        let more = json!({"confirm": true, "n_predict": 4000, "repeats": 9});
        d.act("/api/bench/start", bench(more)).await;
        tokio::time::sleep(Duration::from_millis(wait)).await;
        d.act("/api/bench/cancel", json!({})).await;
        let begun = Instant::now();
        bench_is(&d, "cancelled").await;
        let took = begun.elapsed();
        assert!(took < Duration::from_secs(6), "{wait} ms: {took:?}");
        let s = d.state().await;
        assert_eq!(
            (&s["profile"]["active"], &s["server"]["phase"]),
            (&json!("small2"), &json!("running")),
            "{wait} ms"
        );
        assert_eq!(d.slots(A).await, [8192], "{wait} ms");
        assert_eq!(d.model(C).await["status"], "loaded", "{wait} ms");
    }
}

#[tokio::test]
async fn profiles_are_added_renamed_and_deleted() {
    let d = Dash::new(json!({})).await;
    d.project("one", "", "");
    let edit = |what: &str| format!("/api/profile/{what}");
    let file = d.read("projects/one.toml");

    // Nothing is loaded yet. A copy stays in the file of the one it is made from.
    d.fails(&edit("add"), json!({"name": "x"}), "No model is loaded")
        .await;
    let r = d
        .act(&edit("add"), json!({"name": "mine", "from": "one/p"}))
        .await;
    assert_eq!(r["name"], "one/mine");
    assert!(d.read("projects/one.toml").starts_with(&file));

    // What is set up stays set up under its new name, and can be checked by it.
    d.act("/api/profile/apply", json!({"name": "one/mine"}))
        .await;
    d.act(&edit("rename"), json!({"name": "one/mine", "to": "late"}))
        .await;
    let s = d.state().await;
    assert_eq!(s["profile"]["active"], "late", "{s}");
    assert_eq!(s["lease"]["holder"]["profile"], "late", "{s}");
    assert_eq!(d.ok("/api/profile/ready").await["ready"], true);

    // The models loaded now, with the context and slots they run with.
    let r = d.act(&edit("add"), json!({"name": "as it is"})).await;
    assert_eq!(r["name"], "default/as it is");
    let made = d.ok("/api/profiles").await["profiles"]["as it is"]["models"].clone();
    assert_eq!(made, json!([{"id": A, "ctx": 4096, "slots": 1}]));

    // Deleting what is set up forgets it and leaves the server and its model.
    d.act(&edit("delete"), json!({"name": "one/late"})).await;
    assert!(d.state().await["profile"]["active"].is_null());
    assert_eq!(d.model(A).await["status"], "loaded");
    assert_eq!(d.read("projects/one.toml"), file);

    // A program that asked for a profile by name keeps it until its lease is over.
    let lease = d
        .act("/api/lease", json!({"project": "one", "profile": "p"}))
        .await["lease"]
        .clone();
    d.fails(
        &edit("rename"),
        json!({"name": "one/p", "to": "q"}),
        "lease",
    )
    .await;
    d.fails(&edit("delete"), json!({"name": "one/p"}), "lease")
        .await;
    d.act("/api/lease/deny", json!({"id": lease["id"]})).await;
    d.act(&edit("delete"), json!({"name": "one/p"})).await;
}
