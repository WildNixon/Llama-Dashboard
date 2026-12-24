//! Small models with random weights, one for each thing the supported
//! architectures do differently. The numbers come from a fixed sequence, so a
//! reference made once with a real llama.cpp stays valid.

#![allow(dead_code)]

use std::path::{Path, PathBuf};

use candle_core::quantized::gguf_file::{self, Value};
use candle_core::quantized::{GgmlDType, QTensor};
use candle_core::{Device, Tensor};

pub const TOKENS: [u32; 24] = [
    1, 300, 17, 411, 98, 300, 275, 33, 509, 260, 120, 77, 300, 350, 42, 499, 270, 271, 305, 88,
    411, 98, 301, 460,
];
pub const VOCAB: usize = 512;
const WIDTH: usize = 256;
const FF: usize = 512;

pub const ALL: [&str; 7] = [
    "llama-rope-freqs",
    "llama-wide-heads",
    "llama-linear",
    "qwen2",
    "phi3-short",
    "phi3-long",
    "lfm2",
];

/// Each model comes with full weights and with compressed ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Weights {
    Full,
    Packed,
}

impl Weights {
    /// The prompt. With compressed weights a rounding that falls the other way
    /// spreads through these random models, so theirs is short.
    pub fn tokens(self) -> &'static [u32] {
        match self {
            Self::Full => &TOKENS,
            Self::Packed => &TOKENS[..8],
        }
    }
}

pub fn file_name(name: &str, weights: Weights) -> String {
    match weights {
        Weights::Full => format!("{name}-full"),
        Weights::Packed => format!("{name}-packed"),
    }
}

/// Context size to start llama-server with. The long Phi-3 factors apply only
/// past the original context of 1024.
pub fn server_context(name: &str) -> usize {
    if name == "phi3-long" { 2048 } else { 512 }
}

pub fn write(name: &str, weights: Weights, dir: &Path) -> PathBuf {
    let path = dir.join(file_name(name, weights) + ".gguf");
    let mut model = match name {
        "llama-rope-freqs" => llama_rope_freqs(),
        "llama-wide-heads" => llama_wide_heads(),
        "llama-linear" => llama_linear(),
        "qwen2" => qwen2(),
        "phi3-short" | "phi3-long" => phi3(),
        "lfm2" => lfm2(),
        other => panic!("no such model: {other}"),
    };
    if weights == Weights::Full {
        model.unpack();
    }
    model.save(&path);
    path
}

pub struct Builder {
    arch: &'static str,
    metadata: Vec<(String, Value)>,
    tensors: Vec<(String, Tensor, GgmlDType)>,
    random: Random,
    kind: GgmlDType,
}

impl Builder {
    pub fn new(arch: &'static str, layers: u32, heads: u32, kind: GgmlDType) -> Self {
        let mut b = Self {
            arch,
            metadata: vec![(
                "general.architecture".into(),
                Value::String(arch.to_string()),
            )],
            tensors: Vec::new(),
            random: Random(0x9e37_79b9_7f4a_7c15),
            kind,
        };
        b.set("block_count", Value::U32(layers));
        b.set("context_length", Value::U32(4096));
        b.set("embedding_length", Value::U32(WIDTH as u32));
        b.set("feed_forward_length", Value::U32(FF as u32));
        b.set("attention.head_count", Value::U32(heads));
        b.set("attention.layer_norm_rms_epsilon", Value::F32(1e-5));
        b.tokenizer();
        b
    }

    pub fn set(&mut self, key: &str, value: Value) {
        let key = format!("{}.{key}", self.arch);
        self.metadata.retain(|(k, _)| *k != key);
        self.metadata.push((key, value));
    }

    pub fn set_plain(&mut self, key: &str, value: Value) {
        self.metadata.push((key.into(), value));
    }

    fn tokenizer(&mut self) {
        let mut tokens = vec!["<unk>".to_string(), "<s>".into(), "</s>".into()];
        let mut kinds = vec![2, 3, 3];
        for byte in 0..256 {
            tokens.push(format!("<0x{byte:02X}>"));
            kinds.push(6);
        }
        for i in tokens.len()..VOCAB {
            tokens.push(format!("\u{2581}w{i}"));
            kinds.push(1);
        }
        let list = |items: Vec<Value>| Value::Array(items);
        self.set_plain("tokenizer.ggml.model", Value::String("llama".into()));
        self.set_plain(
            "tokenizer.ggml.scores",
            list((0..VOCAB).map(|i| Value::F32(-(i as f32))).collect()),
        );
        self.set_plain(
            "tokenizer.ggml.token_type",
            list(kinds.into_iter().map(Value::I32).collect()),
        );
        self.set_plain(
            "tokenizer.ggml.tokens",
            list(tokens.into_iter().map(Value::String).collect()),
        );
        self.set_plain("tokenizer.ggml.bos_token_id", Value::U32(1));
        self.set_plain("tokenizer.ggml.eos_token_id", Value::U32(2));
    }

    fn raw(&mut self, name: &str, data: Vec<f32>, shape: &[usize], kind: GgmlDType) {
        let t = Tensor::from_vec(data, shape, &Device::Cpu).unwrap();
        self.tensors.push((name.to_string(), t, kind));
    }

    /// A matrix from `from` numbers to `to` that keeps their size on average.
    fn matrix(&mut self, name: &str, to: usize, from: usize) {
        self.matrix_as(name, to, from, self.kind);
    }

    fn matrix_as(&mut self, name: &str, to: usize, from: usize, kind: GgmlDType) {
        let scale = 1.0 / (from as f32).sqrt();
        let data = self.random.normal(to * from, scale);
        self.raw(name, data, &[to, from], kind);
    }

    fn vector(&mut self, name: &str, size: usize, middle: f32, spread: f32) {
        let data = self
            .random
            .normal(size, spread)
            .into_iter()
            .map(|v| v + middle)
            .collect();
        self.raw(name, data, &[size], GgmlDType::F32);
    }

    fn ends(&mut self, output_norm: &str, separate_output: Option<GgmlDType>) {
        // Small enough that a tied output gives scores of an ordinary size.
        let table = self.random.normal(VOCAB * WIDTH, 0.15);
        self.raw("token_embd.weight", table, &[VOCAB, WIDTH], self.kind);
        self.vector(&format!("{output_norm}.weight"), WIDTH, 1.0, 0.2);
        if let Some(kind) = separate_output {
            self.matrix_as("output.weight", VOCAB, WIDTH, kind);
        }
    }

    fn feed_forward(&mut self, prefix: &str) {
        self.vector(&format!("{prefix}.ffn_norm.weight"), WIDTH, 1.0, 0.2);
        self.matrix(&format!("{prefix}.ffn_gate.weight"), FF, WIDTH);
        self.matrix(&format!("{prefix}.ffn_up.weight"), FF, WIDTH);
        self.matrix(&format!("{prefix}.ffn_down.weight"), WIDTH, FF);
    }

    fn attention(&mut self, prefix: &str, all: usize, shared: usize) {
        self.vector(&format!("{prefix}.attn_norm.weight"), WIDTH, 1.0, 0.2);
        self.matrix(&format!("{prefix}.attn_q.weight"), all, WIDTH);
        self.matrix(&format!("{prefix}.attn_k.weight"), shared, WIDTH);
        self.matrix(&format!("{prefix}.attn_v.weight"), shared, WIDTH);
        self.matrix(&format!("{prefix}.attn_output.weight"), WIDTH, all);
    }

    fn unpack(&mut self) {
        for (_, _, kind) in &mut self.tensors {
            // One model has half-precision weights, which real files often use.
            *kind = match kind {
                GgmlDType::Q5K => GgmlDType::F16,
                _ => GgmlDType::F32,
            };
        }
    }

    pub fn save(&self, path: &Path) {
        let packed: Vec<_> = self
            .tensors
            .iter()
            .map(|(name, t, kind)| (name, QTensor::quantize(t, *kind).unwrap()))
            .collect();
        let metadata: Vec<_> = self.metadata.iter().map(|(k, v)| (k.as_str(), v)).collect();
        let tensors: Vec<_> = packed.iter().map(|(k, t)| (k.as_str(), t)).collect();
        let mut file = std::fs::File::create(path).unwrap();
        gguf_file::write(&mut file, &metadata, &tensors).unwrap();
    }
}

/// Llama 3.1: divisors for the rope frequencies, output tied to the token table.
fn llama_rope_freqs() -> Builder {
    let mut b = Builder::new("llama", 3, 8, GgmlDType::Q5K);
    b.set("attention.head_count_kv", Value::U32(2));
    b.set("rope.dimension_count", Value::U32(32));
    b.set("rope.freq_base", Value::F32(500_000.0));
    b.ends("output_norm", None);
    let factors = (0..16).map(|i| 1.0 + i as f32 * 0.45).collect();
    b.raw("rope_freqs.weight", factors, &[16], GgmlDType::F32);
    for i in 0..3 {
        b.attention(&format!("blk.{i}"), 256, 64);
        b.feed_forward(&format!("blk.{i}"));
    }
    b
}

/// Mistral-Nemo: heads of 128 where width / heads gives 64.
fn llama_wide_heads() -> Builder {
    let mut b = Builder::new("llama", 3, 4, GgmlDType::Q4K);
    b.set("attention.head_count_kv", Value::U32(2));
    b.set("attention.key_length", Value::U32(128));
    b.set("attention.value_length", Value::U32(128));
    b.set("rope.dimension_count", Value::U32(128));
    b.set("rope.freq_base", Value::F32(1_000_000.0));
    b.ends("output_norm", Some(GgmlDType::Q6K));
    for i in 0..3 {
        b.attention(&format!("blk.{i}"), 512, 256);
        b.feed_forward(&format!("blk.{i}"));
    }
    b
}

/// Linear context stretching, no separate key/value heads.
fn llama_linear() -> Builder {
    let mut b = Builder::new("llama", 2, 4, GgmlDType::Q8_0);
    b.set("rope.scaling.type", Value::String("linear".into()));
    b.set("rope.scaling.factor", Value::F32(4.0));
    b.ends("output_norm", Some(GgmlDType::Q8_0));
    for i in 0..2 {
        b.attention(&format!("blk.{i}"), 256, 256);
        b.feed_forward(&format!("blk.{i}"));
    }
    b
}

/// Bias on queries, keys and values; the mix of types a Q4_K_M file has.
fn qwen2() -> Builder {
    let mut b = Builder::new("qwen2", 3, 8, GgmlDType::Q4K);
    b.set("attention.head_count_kv", Value::U32(4));
    b.set("rope.freq_base", Value::F32(1_000_000.0));
    b.ends("output_norm", Some(GgmlDType::Q6K));
    for i in 0..3 {
        let prefix = format!("blk.{i}");
        b.attention(&prefix, 256, 128);
        b.vector(&format!("{prefix}.attn_q.bias"), 256, 0.0, 0.7);
        b.vector(&format!("{prefix}.attn_k.bias"), 128, 0.0, 0.7);
        b.vector(&format!("{prefix}.attn_v.bias"), 128, 0.0, 0.7);
        b.feed_forward(&prefix);
    }
    b
}

/// Phi-4-mini: joined weights, only part of each head rotated, two sets of
/// rope factors and a magnitude.
fn phi3() -> Builder {
    let mut b = Builder::new("phi3", 3, 4, GgmlDType::Q8_0);
    b.set("attention.head_count_kv", Value::U32(2));
    b.set("rope.dimension_count", Value::U32(48));
    b.set("rope.scaling.original_context_length", Value::U32(1024));
    b.set("rope.scaling.attn_factor", Value::F32(1.19));
    b.ends("output_norm", None);
    let short = (0..24).map(|i| 1.0 + i as f32 * 0.1).collect();
    let long = (0..24).map(|i| 1.2 + i as f32 * 1.5).collect();
    b.raw("rope_factors_short.weight", short, &[24], GgmlDType::F32);
    b.raw("rope_factors_long.weight", long, &[24], GgmlDType::F32);
    for i in 0..3 {
        let prefix = format!("blk.{i}");
        b.vector(&format!("{prefix}.attn_norm.weight"), WIDTH, 1.0, 0.2);
        b.matrix(&format!("{prefix}.attn_qkv.weight"), 256 + 128 + 128, WIDTH);
        b.matrix(&format!("{prefix}.attn_output.weight"), WIDTH, 256);
        b.vector(&format!("{prefix}.ffn_norm.weight"), WIDTH, 1.0, 0.2);
        b.matrix(&format!("{prefix}.ffn_up.weight"), 2 * FF, WIDTH);
        b.matrix(&format!("{prefix}.ffn_down.weight"), WIDTH, FF);
    }
    b
}

/// LFM2: short convolutions between attention layers, normalised queries and keys.
fn lfm2() -> Builder {
    let mut b = Builder::new("lfm2", 4, 4, GgmlDType::Q4K);
    let kv = [0, 2, 0, 2];
    b.set(
        "attention.head_count_kv",
        Value::Array(kv.iter().map(|n| Value::I32(*n)).collect()),
    );
    b.set("shortconv.l_cache", Value::U32(3));
    b.set("rope.freq_base", Value::F32(1_000_000.0));
    b.set("vocab_size", Value::U32(VOCAB as u32));
    b.ends("token_embd_norm", None);
    for (i, kv) in kv.into_iter().enumerate() {
        let prefix = format!("blk.{i}");
        if kv > 0 {
            b.attention(&prefix, 256, 128);
            b.vector(&format!("{prefix}.attn_q_norm.weight"), 64, 1.0, 0.2);
            b.vector(&format!("{prefix}.attn_k_norm.weight"), 64, 1.0, 0.2);
        } else {
            b.vector(&format!("{prefix}.attn_norm.weight"), WIDTH, 1.0, 0.2);
            let kernel = b.random.normal(WIDTH * 3, 0.6);
            b.raw(
                &format!("{prefix}.shortconv.conv.weight"),
                kernel,
                &[WIDTH, 3],
                GgmlDType::F32,
            );
            b.matrix(
                &format!("{prefix}.shortconv.in_proj.weight"),
                3 * WIDTH,
                WIDTH,
            );
            b.matrix(&format!("{prefix}.shortconv.out_proj.weight"), WIDTH, WIDTH);
        }
        b.feed_forward(&prefix);
    }
    b
}

struct Random(u64);

impl Random {
    fn next(&mut self) -> f64 {
        // splitmix64
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    }

    fn normal(&mut self, count: usize, spread: f32) -> Vec<f32> {
        (0..count)
            .map(|_| {
                let radius = (-2.0 * (1.0 - self.next()).ln()).sqrt();
                let angle = std::f64::consts::TAU * self.next();
                (radius * angle.cos()) as f32 * spread
            })
            .collect()
    }
}
