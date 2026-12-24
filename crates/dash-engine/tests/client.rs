mod common;
#[path = "common/server.rs"]
mod server;
use common::{folder, real};
use dash_engine::client::Client;
use server::{Server, until};
use std::time::Duration;

const SECOND: Duration = Duration::from_secs(1);

/// The same questions to the fake server, in both habits, and to a real one.
async fn talk(server: Server) {
    let c = &server.client;
    assert!(c.props(None).await.unwrap()["role"] == "router");
    let a = server.status("a").await;
    assert_eq!(
        (a.status.as_str(), a.port, a.failed),
        ("unloaded", None, false)
    );
    assert_eq!((a.ctx_per_slot, a.slots), (Some(512), Some(2)));
    let b = server.status("b").await;
    assert_eq!((b.ctx_per_slot, b.slots), (Some(1024), None));

    let refused = c.slots(Some("a"), SECOND).await.unwrap_err();
    assert_eq!(refused.code, 400);
    assert_eq!(
        server.status("a").await.status,
        "unloaded",
        "a reading loads nothing"
    );
    let unknown = c.load("zzz").await.unwrap_err();
    assert_eq!(unknown.text, "Model 'zzz' is not in models.ini.");
    assert!(
        c.unload("a").await.is_ok(),
        "already out is what was asked for"
    );

    server.loaded("a").await;
    assert!(
        c.load("a").await.is_ok(),
        "already in is what was asked for"
    );
    assert!(server.status("a").await.port.is_some());
    let slots = c.slots(Some("a"), SECOND).await.unwrap();
    assert_eq!(slots.len(), 2);
    assert_eq!(
        (slots[0].n_ctx, slots[0].ctx_used, slots[0].busy),
        (512, 0, false)
    );

    let prompt = "a b c d e f g h i j";
    let one = c.generate("a", prompt, 8, 3, true).await.unwrap();
    assert_eq!((one.out_tokens, one.cached_tokens), (8, 0));
    assert_eq!(one.probs.len(), 8);
    assert!(
        one.probs
            .iter()
            .all(|(_, p, top)| *p > 0.0 && *p <= 1.0 && top.len() == 3),
        "{:?}",
        one.probs
    );
    assert_eq!(
        one.probs.iter().map(|t| t.0.as_str()).collect::<String>(),
        one.text
    );
    let two = c.generate("a", prompt, 8, 0, true).await.unwrap();
    assert_eq!(
        (two.text, two.cached_tokens, two.probs.len()),
        (one.text, 0, 0)
    );

    let m = c.metrics(Some("a"), SECOND).await.unwrap();
    assert_eq!(m.out_tokens, 16.0);
    assert_eq!(m.prompt_tokens, 2.0 * one.prompt_tokens as f64);
    assert!(m.out_seconds >= 0.0 && m.deferred == 0);

    let long = "word ".repeat(700);
    let error = c.generate("a", &long, 8, 0, true).await.unwrap_err();
    assert_eq!(error.code, 400);
    assert!(
        error.text.contains("exceeds the available context size"),
        "{error}"
    );

    // Slots of a running generation, then the client goes away.
    let running = {
        let c = c.clone();
        tokio::spawn(async move { c.generate("a", "x y z", 400, 0, true).await })
    };
    let mut busy = Default::default();
    until("a slot generates", async || {
        let slots = c.slots(Some("a"), SECOND).await.unwrap_or_default();
        match slots.into_iter().find(|s| s.busy && s.decoded > 2) {
            Some(slot) => busy = slot,
            None => return false,
        }
        true
    })
    .await;
    assert!(busy.task.is_some());
    assert!(
        busy.ctx_used <= busy.prompt_total + busy.decoded,
        "{busy:?}"
    );
    assert_eq!(
        busy.prompt_total,
        busy.prompt_processed + busy.prompt_cached
    );
    running.abort();
    until("the server stops too", async || {
        c.slots(Some("a"), SECOND)
            .await
            .is_ok_and(|s| s.iter().all(|s| !s.busy))
    })
    .await;

    c.load("c 3").await.unwrap();
    until("the missing file fails", async || {
        server.status("c 3").await.failed
    })
    .await;
    assert!(server.status("c 3").await.exit_code.is_some());

    let ini = server.dir.join("models.ini");
    let text = std::fs::read_to_string(&ini).unwrap();
    std::fs::write(&ini, text.replace("parallel = 2", "parallel = 1")).unwrap();
    c.reload_preset().await.unwrap();
    assert_eq!(server.status("a").await.slots, Some(1));
}

#[tokio::test]
async fn the_older_build() {
    talk(Server::start(r#"{"gen_tps": 100}"#).await).await;
}

#[tokio::test]
async fn the_newer_build() {
    talk(Server::start(r#"{"gen_tps": 100, "build": "b13681"}"#).await).await;
}

#[tokio::test]
#[ignore = "needs REAL_LLAMA_SERVER and REAL_MODEL"]
async fn a_real_build() {
    let (exe, model) = real().expect("set REAL_LLAMA_SERVER and REAL_MODEL");
    talk(Server::run(folder(), &exe, &model, "{}").await).await;
}

#[tokio::test]
async fn a_reading_that_takes_too_long_is_not_cut_off() {
    let server = Server::start(r#"{"prompt_tps": 300}"#).await;
    server.loaded("a").await;
    let c = server.client.clone();
    let call = tokio::spawn(async move { c.generate("a", &"word ".repeat(400), 1, 0, true).await });
    until("the prompt is being read", async || {
        String::from_utf8_lossy(&server.log()).contains("processing task")
    })
    .await;
    for _ in 0..3 {
        let error = server
            .client
            .slots(Some("a"), Duration::from_millis(100))
            .await
            .unwrap_err();
        assert_eq!(error.code, 0);
        assert!(error.text.contains("within 0.1 s"), "{error}");
    }
    // This one joins the reading that is already waiting.
    assert_eq!(
        server
            .client
            .slots(Some("a"), Duration::from_secs(5))
            .await
            .unwrap()
            .len(),
        2
    );
    call.await.unwrap().unwrap();
    let log = String::from_utf8_lossy(&server.log()).into_owned();
    assert!(
        !log.contains("cancel") && !log.contains("http client error"),
        "{log}"
    );
}

#[tokio::test]
async fn nobody_there() {
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let c = Client::new(format!("http://127.0.0.1:{port}"));
    let error = c.models().await.unwrap_err();
    assert_eq!(error.code, 0);
    assert!(
        error.text.contains("Check that llama-server is running"),
        "{error}"
    );
    assert_eq!(
        c.metrics(None, Duration::from_secs(5))
            .await
            .unwrap_err()
            .code,
        0
    );
}
