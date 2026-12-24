mod common;
use common::{fake_exe, folder};
use dash_engine::fit::{beside, estimate};
use dash_types::ProfileModel;
use std::path::Path;

#[tokio::test]
async fn an_estimate_and_its_failures() {
    let dir = folder();
    let model = dir.join("m.gguf");
    std::fs::File::create(&model)
        .unwrap()
        .set_len(200 << 20)
        .unwrap();
    let wanted = ProfileModel {
        ctx: Some(3200),
        slots: Some(2),
        ..ProfileModel::default()
    };
    let fit = estimate(&fake_exe(), &model, "m", &wanted, 99).await;
    assert_eq!(fit.error, None);
    assert_eq!(
        (fit.model_mib, fit.context_mib, fit.total_mib),
        (200.0, 200.0, 500.0)
    );

    let fit = estimate(&fake_exe(), &dir.join("gone.gguf"), "m", &wanted, 99).await;
    let error = fit.error.unwrap();
    assert!(error.contains("failed to open GGUF file"), "{error}");
    let fit = estimate(
        &beside(&dir.join("llama-server.exe")),
        &model,
        "m",
        &wanted,
        99,
    )
    .await;
    let error = fit.error.unwrap();
    assert!(
        error.contains("llama-fit-params.exe") && error.contains("beside llama-server"),
        "{error}"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn it_is_beside_the_server() {
    assert_eq!(
        beside(Path::new("/x/llama-server")),
        Path::new("/x/llama-fit-params")
    );
}

#[tokio::test]
#[ignore = "needs REAL_LLAMA_SERVER and REAL_MODEL"]
async fn a_real_build() {
    let (exe, model) = common::real().expect("set REAL_LLAMA_SERVER and REAL_MODEL");
    // Its libraries are found through LD_LIBRARY_PATH, which the caller sets.
    let mut wanted = ProfileModel {
        ctx: Some(4096),
        slots: Some(2),
        ..ProfileModel::default()
    };
    let plain = estimate(&beside(&exe), Path::new(&model), "m", &wanted, 0).await;
    assert_eq!(plain.error, None);
    assert!(plain.model_mib > 0.0 && plain.context_mib > 0.0);
    wanted.flags.insert("cache-type-k".into(), "q8_0".into());
    wanted.flags.insert("metrics".into(), "true".into());
    let smaller = estimate(&beside(&exe), Path::new(&model), "m", &wanted, 0).await;
    assert_eq!(smaller.error, None);
    assert!(smaller.context_mib < plain.context_mib);
    let error = estimate(&beside(&exe), Path::new("/gone.gguf"), "m", &wanted, 0)
        .await
        .error;
    assert!(error.unwrap().contains("failed to open GGUF file"));
}
