//! The program as a user runs it, against answers kept from llama.cpp b9524.

mod common;
#[path = "common/tokens.rs"]
mod tokens;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use candle_core::Device;
use candle_core::quantized::GgmlDType;
use candle_core::quantized::gguf_file::Value as Meta;
use common::{Builder, Weights};
use dash_lab::check::{Reference, compare};
use dash_lab::config::ModelConfig;
use dash_lab::gguf::GgufFile;
use dash_lab::model::{Arithmetic, Model};
use serde_json::Value;

fn reference_path(name: &str, weights: Weights) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/references")
        .join(common::file_name(name, weights) + ".json")
}

fn lab(command: &str, model: &Path, tokens: &[u32], reference: &Path, more: &[&Path]) -> Output {
    let tokens: Vec<_> = tokens.iter().map(u32::to_string).collect();
    Command::new(env!("CARGO_BIN_EXE_dash-lab"))
        .arg(command)
        .arg("--model")
        .arg(model)
        .args(["--tokens", &tokens.join(",")])
        .arg("--reference")
        .arg(reference)
        .args(more)
        .output()
        .unwrap()
}

/// Runs a check that must be refused, and returns what it said.
fn refusal(model: &Path, tokens: &[u32], reference: &Path) -> String {
    let done = lab("check", model, tokens, reference, &[]);
    let said = String::from_utf8_lossy(&done.stderr).into_owned();
    assert_eq!(done.status.code(), Some(1), "{said}");
    said
}

#[test]
fn check_passes_for_every_supported_model() {
    let dir = tempfile::tempdir().unwrap();
    for name in common::ALL {
        for weights in [Weights::Full, Weights::Packed] {
            let model = common::write(name, weights, dir.path());
            let reference = reference_path(name, weights);
            let done = lab("check", &model, weights.tokens(), &reference, &[]);
            let said = String::from_utf8_lossy(&done.stdout);
            assert!(done.status.success(), "{name} {weights:?}: {said}{done:?}");
            assert!(said.contains("Memory needed"), "{said}");
            assert!(said.contains("Matches llama.cpp"), "{said}");
        }
    }
}

#[test]
fn run_writes_the_numbers_and_the_page() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("new/out");
    let model = common::write("lfm2", Weights::Full, dir.path());
    let reference = reference_path("lfm2", Weights::Full);
    let flag = Path::new("--out");
    let done = lab("run", &model, &tokens::TOKENS, &reference, &[flag, &out]);
    assert!(done.status.success(), "{done:?}");

    let lab: Value = serde_json::from_slice(&std::fs::read(out.join("lab.json")).unwrap()).unwrap();
    let n = tokens::TOKENS.len();
    assert_eq!((&lab["layers"], &lab["heads"]), (&4.into(), &4.into()));
    assert_eq!(lab["tokens"], serde_json::json!(tokens::TOKENS));
    // Layers 0 and 2 are convolutions.
    assert_eq!(lab["attention"][0], serde_json::json!([]));
    assert_eq!(lab["entropy_bits"][2], serde_json::json!([]));
    for layer in [1, 3] {
        for head in 0..4 {
            for to in 0..n {
                let row: Vec<f64> = lab["attention"][layer][head][to]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_f64().unwrap())
                    .collect();
                assert_eq!(row.len(), n);
                assert!((row.iter().sum::<f64>() - 1.0).abs() < 1e-4);
                assert!(row[to + 1..].iter().all(|v| *v == 0.0), "looked ahead");
                let bits: f64 = row
                    .iter()
                    .filter(|v| **v > 0.0)
                    .map(|v| -v * v.log2())
                    .sum();
                let given = lab["entropy_bits"][layer][head][to].as_f64().unwrap();
                assert!((bits - given).abs() < 1e-3, "{bits} {given}");
            }
        }
    }
    // The last layer read at the last token is the prediction that was checked.
    let expected = Reference::read(&reference).unwrap().top[0];
    let last = &lab["lens"][3][n - 1][0];
    assert_eq!(last["token"], expected.0);
    assert_eq!(last["text"], format!(" w{}", expected.0));
    assert!((last["p"].as_f64().unwrap() - expected.1.exp()).abs() < 1e-3);
    assert_eq!(lab["lens"][0][0].as_array().unwrap().len(), 5);

    let page = std::fs::read_to_string(out.join("lab.html")).unwrap();
    assert!(page.contains("not why the model answered as it did"));
    assert!(page.contains("\"tolerance\":0.05"));
    assert_eq!(page.matches("id=\"attention-").count(), 2);
    assert!(!page.contains("http://") && !page.contains("https://"));
    assert!(!page.contains("{{"));
    let left: Vec<_> = std::fs::read_dir(&out).unwrap().collect();
    assert_eq!(left.len(), 2, "{left:?}");
}

#[test]
fn nothing_is_drawn_when_the_predictions_differ() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out");
    for weights in [Weights::Full, Weights::Packed] {
        let model = common::write("qwen2", weights, dir.path());
        let mut wrong = Reference::read(&reference_path("qwen2", weights)).unwrap();
        wrong.top[1].1 -= 0.2;
        let path = dir.path().join("wrong.json");
        std::fs::write(&path, serde_json::to_string(&wrong).unwrap()).unwrap();
        let flag = Path::new("--out");
        let done = lab("run", &model, weights.tokens(), &path, &[flag, &out]);
        assert_eq!(done.status.code(), Some(1));
        let said = String::from_utf8_lossy(&done.stderr);
        assert!(said.contains("nothing is drawn"), "{said}");
        assert!(!out.exists());
    }
}

/// Each part of a model's description that is easy to get wrong, got wrong on
/// purpose: the check has to notice.
#[test]
fn the_check_catches_a_misread_model() {
    let dir = tempfile::tempdir().unwrap();
    let catches = |name: &str, mistake: &str, change: fn(&mut ModelConfig)| {
        let path = common::write(name, Weights::Full, dir.path());
        let reference = Reference::read(&reference_path(name, Weights::Full)).unwrap();
        let file = GgufFile::open(&path).unwrap();
        let mut config = ModelConfig::read(&file, reference.n_ctx).unwrap();
        change(&mut config);
        let mut model = Model::load(file, config, Device::Cpu).unwrap();
        let logits = model
            .run(&tokens::TOKENS, Arithmetic::Full, false)
            .unwrap()
            .logits;
        assert!(!compare(&logits, &reference).passed(), "{name}: {mistake}");
    };
    catches("llama-rope-freqs", "divisors left out", |c| {
        c.rope.factors = None
    });
    catches("llama-linear", "stretching left out", |c| {
        c.rope.scale = 1.0
    });
    catches("llama-wide-heads", "wrong pairs", |c| {
        c.rope.interleaved = false
    });
    catches("llama-wide-heads", "heads of 64", |c| {
        c.heads *= 2;
        c.kv_heads.iter_mut().for_each(|kv| *kv *= 2);
        c.head_dim /= 2;
        c.rope.dims /= 2;
    });
    catches("qwen2", "wrong pairs", |c| c.rope.interleaved = true);
    catches("phi3-long", "short factors", |c| {
        c.rope.factors = Some("rope_factors_short.weight".into());
    });
    catches("phi3-short", "magnitude left out", |c| {
        c.rope.magnitude = 1.0
    });
    catches("lfm2", "wrong base", |c| c.rope.base = 10_000.0);
}

#[test]
fn other_architectures_are_refused_by_name() {
    let dir = tempfile::tempdir().unwrap();
    let reference = reference_path("qwen2", Weights::Full);
    for (arch, name) in [
        ("gemma4", "Gemma 4"),
        ("qwen35", "Qwen3.5"),
        ("mamba", "mamba"),
    ] {
        let path = dir.path().join("model.gguf");
        Builder::new(arch, 1, 4, GgmlDType::F32).save(&path);
        let said = refusal(&path, &[1, 2], &reference);
        assert!(
            said.contains(name) && said.contains("supports llama"),
            "{said}"
        );
    }
}

#[test]
fn variants_that_cannot_be_right_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("model.gguf");
    let reference = reference_path("qwen2", Weights::Full);
    for (key, value, word) in [
        ("expert_count", Meta::U32(8), "mixture of experts"),
        ("rope.scaling.type", Meta::String("yarn".into()), "yarn"),
        ("attention.head_count_kv", Meta::U32(3), "do not divide"),
        ("attention.head_count", Meta::U32(0), "attention.head_count"),
    ] {
        let mut model = Builder::new("llama", 1, 4, GgmlDType::F32);
        model.set(key, value);
        model.save(&path);
        let said = refusal(&path, &[1, 2], &reference);
        assert!(said.contains(word), "{said}");
    }
}

/// A header with one tensor of a type Candle does not know (IQ4_XS).
fn with_unknown_compression(arch: &str) -> Vec<u8> {
    let mut bytes = b"GGUF".to_vec();
    let text = |bytes: &mut Vec<u8>, s: &str| {
        bytes.extend((s.len() as u64).to_le_bytes());
        bytes.extend(s.as_bytes());
    };
    bytes.extend(3u32.to_le_bytes());
    bytes.extend(1u64.to_le_bytes());
    bytes.extend(1u64.to_le_bytes());
    text(&mut bytes, "general.architecture");
    bytes.extend(8u32.to_le_bytes());
    text(&mut bytes, arch);
    text(&mut bytes, "token_embd.weight");
    bytes.extend(1u32.to_le_bytes());
    bytes.extend(256u64.to_le_bytes());
    bytes.extend(23u32.to_le_bytes());
    bytes.extend(0u64.to_le_bytes());
    bytes.extend([0; 512]);
    bytes
}

#[test]
fn unreadable_files_get_a_plain_reason() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("model.gguf");
    let reference = reference_path("qwen2", Weights::Full);

    assert!(refusal(&path, &[1], &reference).contains("Check the path"));
    std::fs::write(&path, "not a model").unwrap();
    assert!(refusal(&path, &[1], &reference).contains("cannot be read as a GGUF"));
    std::fs::write(&path, with_unknown_compression("llama")).unwrap();
    assert!(refusal(&path, &[1], &reference).contains("uses a compression"));
    // The architecture comes first even when nothing else can be read.
    std::fs::write(&path, with_unknown_compression("gemma4")).unwrap();
    assert!(refusal(&path, &[1], &reference).contains("Gemma 4"));

    let whole = common::write("qwen2", Weights::Full, dir.path());
    let bytes = std::fs::read(&whole).unwrap();
    std::fs::write(&path, &bytes[..bytes.len() / 2]).unwrap();
    let said = refusal(&path, Weights::Full.tokens(), &reference);
    assert!(said.contains("incomplete"), "{said}");
}

#[test]
fn prompts_that_do_not_fit_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let model = common::write("qwen2", Weights::Full, dir.path());
    let reference = reference_path("qwen2", Weights::Full);
    let said = refusal(&model, &[1, 512], &reference);
    assert!(said.contains("Token 512 does not exist"), "{said}");
    let said = refusal(&model, &[1, 2, 3], &reference);
    assert!(said.contains("other tokens"), "{said}");
    let said = refusal(&model, &vec![5; 4097], &reference);
    assert!(said.contains("at most 4096"), "{said}");

    let bare = dir.path().join("bare.json");
    std::fs::write(&bare, r#"{"top": [[1, -0.5]]}"#).unwrap();
    let out = dir.path().join("out");
    let flag = Path::new("--out");
    let done = lab("run", &model, &vec![5; 513], &bare, &[flag, &out]);
    let said = String::from_utf8_lossy(&done.stderr);
    assert!(said.contains("at most 512 can be drawn"), "{said}");
    assert!(!out.exists());
}
