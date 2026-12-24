//! Compares every small model with a real llama-server and keeps its answers
//! as the references the other tests use.
//!
//! Skipped unless `LLAMA_REAL_B9524` (or `LLAMA_REAL_B13681`) names a
//! llama-server or the folder it is in. `LAB_WRITE_REFERENCES=1` with b9524
//! rewrites `tests/references`.

mod common;
#[path = "common/context.rs"]
mod context;
#[path = "common/tokens.rs"]
mod tokens;

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use candle_core::Device;
use common::Weights;
use dash_lab::check::{Comparison, Reference, compare};
use dash_lab::config::ModelConfig;
use dash_lab::gguf::GgufFile;
use dash_lab::model::{Arithmetic, Model};
use dash_lab::server::Server;

struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Settings that keep llama.cpp itself from rounding on the way. With its usual
/// ones the attention cache is in half precision.
const CLOSEST: [&str; 6] = ["-ctk", "f32", "-ctv", "f32", "-fa", "off"];

fn start(program: &Path, model: &Path, context: usize, more: &[&str]) -> (Running, String) {
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let child = Command::new(program)
        .args(["--host", "127.0.0.1", "--port", &port.to_string()])
        .args([
            "-c",
            &context.to_string(),
            "-np",
            "1",
            "-t",
            "2",
            "-ngl",
            "0",
        ])
        .arg("--no-warmup")
        .args(more)
        .arg("-m")
        .arg(model)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut running = Running(child);
    let url = format!("http://127.0.0.1:{port}");
    let since = Instant::now();
    loop {
        if let Some(status) = running.0.try_wait().unwrap() {
            panic!("llama-server stopped with {status} for {}", model.display());
        }
        let ready = ureq::get(format!("{url}/health")).call();
        if ready.is_ok() {
            return (running, url);
        }
        assert!(since.elapsed() < Duration::from_secs(30), "no answer");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn program(variable: &str) -> Option<PathBuf> {
    let path = PathBuf::from(std::env::var_os(variable)?);
    let path = if path.is_dir() {
        path.join("llama-server")
    } else {
        path
    };
    assert!(
        path.exists(),
        "{variable} names {}, which is not there",
        path.display()
    );
    Some(path)
}

fn compare_all(variable: &str) {
    let Some(program) = program(variable) else {
        eprintln!("skipped: {variable} is not set");
        return;
    };
    let write =
        variable == "LLAMA_REAL_B9524" && std::env::var_os("LAB_WRITE_REFERENCES").is_some();
    let dir = tempfile::tempdir().unwrap();
    for name in common::ALL {
        for weights in [Weights::Full, Weights::Packed] {
            let path = common::write(name, weights, dir.path());
            let label = common::file_name(name, weights);

            let (reference, result) = ask_and_compare(&program, &path, name, weights, &CLOSEST);
            eprintln!("{variable} {label}: {:.5}", result.max_difference);
            assert!(result.passed(), "{label}: {:?}", result.problems);
            if weights == Weights::Full {
                assert!(result.max_difference < 0.001, "{label}");
            }
            if write {
                keep(reference, &label);
            }

            // Compressed weights are only reported: with the usual settings
            // llama.cpp's own answer moves by a few hundredths.
            let (_, usual) = ask_and_compare(&program, &path, name, weights, &[]);
            eprintln!(
                "{variable} {label}, usual settings: {:.5}",
                usual.max_difference
            );
            assert!(
                weights == Weights::Packed || usual.passed(),
                "{label}: {:?}",
                usual.problems
            );
        }
    }
}

fn ask_and_compare(
    program: &Path,
    path: &Path,
    name: &str,
    weights: Weights,
    more: &[&str],
) -> (Reference, Comparison) {
    let context = context::server_context(name);
    let (_running, url) = start(program, path, context, more);
    let reference = Server::new(&url, None)
        .unwrap()
        .reference(weights.tokens())
        .unwrap();
    assert_eq!(reference.top.len(), 10);
    assert_eq!(reference.n_ctx, Some(context));

    let file = GgufFile::open(path).unwrap();
    let config = ModelConfig::read(&file, reference.n_ctx).unwrap();
    let mut model = Model::load(file, config, Device::Cpu).unwrap();
    let arithmetic = match weights {
        Weights::Full => Arithmetic::Full,
        Weights::Packed => Arithmetic::Rounded,
    };
    let logits = model
        .run(weights.tokens(), arithmetic, false)
        .unwrap()
        .logits;
    let result = compare(&logits, &reference);
    (reference, result)
}

fn keep(reference: Reference, label: &str) {
    let kept = Reference {
        model: Some(label.to_string()),
        ..reference
    };
    let to = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/references")
        .join(format!("{label}.json"));
    std::fs::write(to, serde_json::to_string(&kept).unwrap() + "\n").unwrap();
}

#[test]
fn every_model_matches_llama_cpp_b9524() {
    compare_all("LLAMA_REAL_B9524");
}

#[test]
fn every_model_matches_llama_cpp_b13681() {
    compare_all("LLAMA_REAL_B13681");
}

#[test]
fn text_is_split_and_checked_through_the_server() {
    let Some(program) = program("LLAMA_REAL_B9524") else {
        eprintln!("skipped: LLAMA_REAL_B9524 is not set");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let model = common::write("llama-linear", Weights::Packed, dir.path());
    let (_running, url) = start(&program, &model, 512, &CLOSEST);
    let out = dir.path().join("out");
    let done = Command::new(env!("CARGO_BIN_EXE_dash-lab"))
        .args([
            "run",
            "--prompt",
            "w300 w411 w500",
            "--server",
            &url,
            "--model",
        ])
        .arg(&model)
        .arg("--out")
        .arg(&out)
        .output()
        .unwrap();
    assert!(
        done.status.success(),
        "{}",
        String::from_utf8_lossy(&done.stderr)
    );
    let lab: serde_json::Value =
        serde_json::from_slice(&std::fs::read(out.join("lab.json")).unwrap()).unwrap();
    assert_eq!(
        lab["tokens"][0], 1,
        "llama-server puts the start token first"
    );
    // The word tokens cannot be built up from letters in this small vocabulary,
    // so the server splits the text into single characters and bytes.
    let texts = lab["token_texts"].as_array().unwrap();
    let text: String = texts[1..].iter().map(|t| t.as_str().unwrap()).collect();
    assert!(text.contains("w300") && text.ends_with("w500"), "{text:?}");
}

/// With its usual settings llama.cpp moves by more than the limit for this
/// model, and `--engine` is the way out.
fn a_failed_server_check_points_to_the_engine(variable: &str) {
    let Some(program) = program(variable) else {
        eprintln!("skipped: {variable} is not set");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let model = common::write("lfm2", Weights::Packed, dir.path());
    let tokens: Vec<_> = Weights::Packed
        .tokens()
        .iter()
        .map(u32::to_string)
        .collect();
    let check = |from: &str, value: &std::ffi::OsStr| {
        Command::new(env!("CARGO_BIN_EXE_dash-lab"))
            .args(["check", "--tokens", &tokens.join(","), "--model"])
            .arg(&model)
            .arg(from)
            .arg(value)
            .output()
            .unwrap()
    };
    let (mut running, url) = start(&program, &model, 512, &[]);
    let done = check("--server", url.as_ref());
    assert_eq!(done.status.code(), Some(1));
    let said = String::from_utf8_lossy(&done.stderr);
    assert!(said.contains("Use --engine"), "{said}");

    let done = check("--engine", program.as_ref());
    assert!(done.status.success(), "{done:?}");
    // Someone else's server is left alone.
    assert!(running.0.try_wait().unwrap().is_none());
}

#[test]
fn a_failed_server_check_points_to_the_engine_b9524() {
    a_failed_server_check_points_to_the_engine("LLAMA_REAL_B9524");
}

#[test]
fn a_failed_server_check_points_to_the_engine_b13681() {
    a_failed_server_check_points_to_the_engine("LLAMA_REAL_B13681");
}
