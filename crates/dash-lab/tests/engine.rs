//! `--engine`: a llama-server started for one question and always stopped.
//!
//! The parts that need a real llama-server are skipped unless
//! `LLAMA_REAL_B9524` or `LLAMA_REAL_B13681` names one or the folder it is in.
#![cfg(target_os = "linux")]

mod common;
#[path = "common/context.rs"]
mod context;
#[path = "common/tokens.rs"]
mod tokens;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use common::Weights;
use dash_lab::check::Reference;

const BUILDS: [&str; 2] = ["LLAMA_REAL_B9524", "LLAMA_REAL_B13681"];

fn real(variable: &str) -> Option<PathBuf> {
    let Some(path) = std::env::var_os(variable).map(PathBuf::from) else {
        eprintln!("skipped: {variable} is not set");
        return None;
    };
    Some(if path.is_dir() {
        path.join("llama-server")
    } else {
        path
    })
}

/// An engine that notes its process number and its arguments, then becomes
/// `then`.
struct Noted {
    program: PathBuf,
    note: PathBuf,
    arguments: PathBuf,
}

impl Noted {
    fn new(dir: &Path, then: &str) -> Self {
        let noted = Self {
            program: dir.join("engine.sh"),
            note: dir.join("pid"),
            arguments: dir.join("arguments"),
        };
        let script = format!(
            "#!/bin/sh\necho \"$@\" > '{}'\necho $$ > '{}'\n{then}\n",
            noted.arguments.display(),
            noted.note.display()
        );
        std::fs::write(&noted.program, script).unwrap();
        let mode = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(&noted.program, mode).unwrap();
        noted
    }

    fn around(dir: &Path, real: &Path) -> Self {
        Self::new(dir, &format!("exec '{}' \"$@\"", real.display()))
    }

    /// Waits for the engine to have started.
    fn pid(&self) -> u32 {
        let since = Instant::now();
        loop {
            let note = std::fs::read_to_string(&self.note).unwrap_or_default();
            if let Ok(pid) = note.trim().parse() {
                return pid;
            }
            assert!(since.elapsed() < Duration::from_secs(10), "never started");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn assert_gone(&self) {
        let pid = self.pid();
        let since = Instant::now();
        while alive(pid) {
            assert!(
                since.elapsed() < Duration::from_secs(5),
                "process {pid} was left behind"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// A process that has ended but was not collected yet does not count.
fn alive(pid: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .is_ok_and(|stat| !stat.rsplit(") ").next().unwrap_or("").starts_with('Z'))
}

fn lab(command: &str, engine: &Path, model: &Path, tokens: &[u32]) -> Command {
    let mut lab = Command::new(env!("CARGO_BIN_EXE_dash-lab"));
    lab.arg(command)
        .arg("--engine")
        .arg(engine)
        .arg("--model")
        .arg(model);
    if !tokens.is_empty() {
        let tokens: Vec<_> = tokens.iter().map(u32::to_string).collect();
        lab.args(["--tokens", &tokens.join(",")]);
    }
    lab
}

fn said(done: &Output) -> String {
    String::from_utf8_lossy(&done.stderr).into_owned()
}

#[test]
fn a_reference_comes_from_an_engine_with_the_right_settings() {
    for build in BUILDS {
        let Some(real) = real(build) else { continue };
        let dir = tempfile::tempdir().unwrap();
        let engine = Noted::around(dir.path(), &real);
        for name in ["qwen2", "lfm2", "phi3-long"] {
            let model = common::write(name, Weights::Packed, dir.path());
            let out = dir.path().join("reference.json");
            let tokens = Weights::Packed.tokens();
            let context = context::server_context(name).to_string();
            let done = lab("reference", &engine.program, &model, tokens)
                .args(["--ctx", &context])
                .arg("--out")
                .arg(&out)
                // A setting of the user's own that would otherwise fail the start.
                .env("LLAMA_API_KEY", "secret")
                .output()
                .unwrap();
            assert!(done.status.success(), "{build} {name}: {}", said(&done));
            engine.assert_gone();

            let arguments = std::fs::read_to_string(&engine.arguments).unwrap();
            for setting in ["-ngl 0", "-dev none", "-ctk f32 -ctv f32 -fa off"] {
                assert!(arguments.contains(setting), "{arguments}");
            }
            let made = Reference::read(&out).unwrap();
            let kept = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/references")
                .join(common::file_name(name, Weights::Packed) + ".json");
            let kept = Reference::read(&kept).unwrap();
            assert_eq!(made.tokens, kept.tokens);
            for (a, b) in made.top.iter().zip(&kept.top).take(5) {
                assert_eq!(a.0, b.0, "{build} {name}");
                assert!((a.1 - b.1).abs() < 0.001, "{build} {name}: {a:?} {b:?}");
            }
        }
    }
}

#[test]
fn check_and_run_do_it_all_in_one_command() {
    for build in BUILDS {
        let Some(real) = real(build) else { continue };
        let dir = tempfile::tempdir().unwrap();
        let engine = Noted::around(dir.path(), &real);
        for name in common::ALL {
            let model = common::write(name, Weights::Packed, dir.path());
            let done = lab("check", &engine.program, &model, Weights::Packed.tokens())
                .output()
                .unwrap();
            assert!(done.status.success(), "{build} {name}: {}", said(&done));
            engine.assert_gone();
        }
        let model = dir.path().join("qwen2-packed.gguf");
        let out = dir.path().join("out");
        let done = lab("run", &engine.program, &model, &[])
            .args(["--prompt", "a cab", "--out"])
            .arg(&out)
            .output()
            .unwrap();
        assert!(done.status.success(), "{build}: {}", said(&done));
        assert!(out.join("lab.html").exists() && out.join("lab.json").exists());
        engine.assert_gone();
    }
}

#[test]
fn a_reference_can_be_made_from_text() {
    for build in BUILDS {
        let Some(real) = real(build) else { continue };
        let dir = tempfile::tempdir().unwrap();
        let engine = Noted::around(dir.path(), &real);
        let model = common::write("llama-linear", Weights::Packed, dir.path());
        let done = lab("reference", &engine.program, &model, &[])
            .args(["--prompt", "a cab"])
            .output()
            .unwrap();
        assert!(done.status.success(), "{}", said(&done));
        // Printed alone, so that it can be piped into a file.
        let made: Reference = serde_json::from_slice(&done.stdout).unwrap();
        assert_eq!(made.tokens.unwrap()[0], 1, "the start token comes first");
        assert_eq!(made.model.as_deref(), Some("llama-linear-packed.gguf"));
        engine.assert_gone();
    }
}

#[test]
fn no_process_is_left_behind_after_a_failure() {
    for build in BUILDS {
        let Some(real) = real(build) else { continue };
        let dir = tempfile::tempdir().unwrap();
        let engine = Noted::around(dir.path(), &real);
        let model = common::write("qwen2", Weights::Packed, dir.path());

        // The engine runs, but refuses a prompt longer than its context.
        let done = lab("reference", &engine.program, &model, &[5; 600])
            .args(["--ctx", "256"])
            .output()
            .unwrap();
        assert_eq!(done.status.code(), Some(1));
        assert!(
            said(&done).contains("refused /completion"),
            "{}",
            said(&done)
        );
        engine.assert_gone();

        // The engine cannot load the file, and its own words are passed on.
        let broken = dir.path().join("broken.gguf");
        std::fs::write(&broken, "not a model").unwrap();
        let done = lab("reference", &engine.program, &broken, &[1])
            .output()
            .unwrap();
        assert_eq!(done.status.code(), Some(1));
        assert!(said(&done).contains("stopped before"), "{}", said(&done));
        assert!(!said(&done).contains("It said: nothing"), "{}", said(&done));
        engine.assert_gone();
    }
}

/// An engine that never answers, stopped in the middle of the wait.
#[test]
fn the_engine_ends_with_dash_lab() {
    for signal in ["INT", "TERM", "KILL"] {
        let dir = tempfile::tempdir().unwrap();
        let engine = Noted::new(dir.path(), "exec sleep 60");
        let model = common::write("qwen2", Weights::Packed, dir.path());
        let mut running = lab("check", &engine.program, &model, &[1, 2])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        assert!(alive(engine.pid()));
        let sent = Command::new("kill")
            .args([&format!("-{signal}"), &running.id().to_string()])
            .status()
            .unwrap();
        assert!(sent.success());
        let status = running.wait().unwrap();
        assert!(!status.success());
        if signal != "KILL" {
            assert_eq!(status.code(), Some(130), "{signal}");
        }
        engine.assert_gone();
    }
}

#[test]
fn a_program_that_is_no_engine_gets_a_plain_reason() {
    let dir = tempfile::tempdir().unwrap();
    let model = common::write("qwen2", Weights::Packed, dir.path());
    let missing = dir.path().join("missing");
    let done = lab("check", &missing, &model, &[1]).output().unwrap();
    assert!(
        said(&done).contains("Check that --engine"),
        "{}",
        said(&done)
    );

    let other = Noted::new(dir.path(), "echo 'wrong program' >&2; exit 3");
    let done = lab("check", &other.program, &model, &[1]).output().unwrap();
    assert!(said(&done).contains("wrong program"), "{}", said(&done));
    other.assert_gone();
}
