//! A llama-server for the tests: the fake one, or a real build named in REAL_LLAMA_SERVER with a model in REAL_MODEL.
use std::{
    path::PathBuf,
    process::Command,
    sync::{
        LazyLock,
        atomic::{AtomicU32, Ordering},
    },
};

static FAKE: LazyLock<PathBuf> = LazyLock::new(|| {
    // Tests of one package do not build another package's program.
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let built = Command::new(cargo)
        .args(["build", "-q", "-p", "fake-llama"])
        .status();
    assert!(built.unwrap().success(), "fake-llama does not build");
    // Newer cargo keeps test programs deeper below the profile's folder than older cargo does.
    let name = format!("fake-llama-server{}", std::env::consts::EXE_SUFFIX);
    let test = std::env::current_exe().unwrap();
    test.ancestors()
        .skip(1)
        .map(|dir| dir.join(&name))
        .find(|exe| exe.is_file())
        .expect("the built fake server is in a folder above this test")
});

pub fn real() -> Option<(PathBuf, String)> {
    let exe = std::env::var("REAL_LLAMA_SERVER").ok()?;
    Some((
        exe.into(),
        std::env::var("REAL_MODEL").expect("REAL_MODEL names a .gguf file"),
    ))
}

pub fn fake_exe() -> PathBuf {
    FAKE.clone()
}

pub fn folder() -> PathBuf {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let n = COUNT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("dash-engine-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}
