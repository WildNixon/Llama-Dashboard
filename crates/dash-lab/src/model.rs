//! One forward pass that keeps what happened on the way.
//!
//! The attention and short-convolution steps are adapted from Candle 0.11
//! (candle-transformers, `quantized_llama.rs` and `quantized_lfm2.rs`),
//! https://github.com/huggingface/candle, licensed MIT OR Apache-2.0; the
//! licence is in `licenses/candle-APACHE-2.0.txt`. Changed here: attention
//! weights and every layer's output are kept, sizes come from the file, the
//! key/value cache and batches are gone, and bias, rope factors, joined
//! query/key/value weights and joined feed-forward weights are added.

use anyhow::{Context, Result, bail};
use candle_core::quantized::{GgmlDType, QMatMul, QTensor};
use candle_core::{D, DType, Device, Module, Tensor};
use candle_nn::ops::{rms_norm, silu, softmax_last_dim};
use serde::Serialize;

use crate::config::{Arch, ModelConfig};
use crate::gguf::GgufFile;
use crate::rope::Rope;

/// How compressed weights are multiplied on the processor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Arithmetic {
    /// Full precision, as llama.cpp does on a graphics card.
    Full,
    /// As llama.cpp does on a processor: the numbers that meet a compressed
    /// matrix are first rounded to 8 bits. The rounding moves predictions by
    /// a few hundredths, so a reference made there is matched best this way.
    Rounded,
}

/// A weight matrix, kept as compressed as the file has it.
enum Matrix {
    /// Unpacked for each multiplication and dropped again.
    Processor(QTensor),
    /// Unpacks as it goes.
    Card(QMatMul),
}

impl Matrix {
    fn forward(&self, x: &Tensor, arithmetic: Arithmetic) -> Result<Tensor> {
        let weight = match self {
            Self::Card(weight) => return Ok(weight.forward(x)?),
            Self::Processor(weight) => weight,
        };
        let unpacked = weight.dequantize(x.device())?.t()?;
        if arithmetic == Arithmetic::Rounded
            && let Some(kind) = rounding_of(weight.dtype())
        {
            let rounded = QTensor::quantize(&x.contiguous()?, kind)?.dequantize(x.device())?;
            return Ok(rounded.matmul(&unpacked)?);
        }
        Ok(x.matmul(&unpacked)?)
    }
}

/// The type llama.cpp rounds the other side to (`vec_dot_type` in ggml-cpu.c).
fn rounding_of(weight: GgmlDType) -> Option<GgmlDType> {
    use GgmlDType::*;
    match weight {
        F32 | F16 | BF16 => None,
        Q4_0 | Q4_1 | Q5_0 | Q5_1 | Q8_0 | Q8_1 => Some(Q8_0),
        Q2K | Q3K | Q4K | Q5K | Q6K | Q8K => Some(Q8K),
    }
}

struct Linear {
    weight: Matrix,
    bias: Option<Tensor>,
}

impl Linear {
    fn load(file: &mut GgufFile, name: &str, device: &Device) -> Result<Self> {
        let weight = file.tensor(&format!("{name}.weight"), device)?;
        let weight = if device.is_cpu() {
            Matrix::Processor(weight)
        } else {
            Matrix::Card(QMatMul::from_qtensor(weight)?)
        };
        let bias = format!("{name}.bias");
        let bias = if file.has(&bias) {
            Some(file.tensor(&bias, device)?.dequantize(device)?)
        } else {
            None
        };
        Ok(Self { weight, bias })
    }

    fn forward(&self, x: &Tensor, arithmetic: Arithmetic) -> Result<Tensor> {
        let y = self.weight.forward(x, arithmetic)?;
        Ok(match &self.bias {
            Some(bias) => y.broadcast_add(bias)?,
            None => y,
        })
    }
}

struct Norm {
    weight: Tensor,
    eps: f32,
}

impl Norm {
    fn load(file: &mut GgufFile, name: &str, eps: f32, device: &Device) -> Result<Self> {
        let weight = file
            .tensor(&format!("{name}.weight"), device)?
            .dequantize(device)?;
        Ok(Self { weight, eps })
    }

    fn forward(&self, x: &Tensor) -> Result<Tensor> {
        Ok(rms_norm(&x.contiguous()?, &self.weight, self.eps)?)
    }
}

enum Projections {
    /// Queries, keys and values.
    Separate(Box<[Linear; 3]>),
    /// Phi-3 stores the three as one matrix.
    Joined(Box<Linear>),
}

struct Attention {
    projections: Projections,
    output: Linear,
    /// LFM2 normalises queries and keys.
    norms: Option<(Norm, Norm)>,
    heads: usize,
    kv_heads: usize,
    head_dim: usize,
}

impl Attention {
    fn load(
        file: &mut GgufFile,
        config: &ModelConfig,
        prefix: &str,
        kv_heads: usize,
        device: &Device,
    ) -> Result<Self> {
        let projections = if file.has(&format!("{prefix}.attn_qkv.weight")) {
            let all = Linear::load(file, &format!("{prefix}.attn_qkv"), device)?;
            Projections::Joined(Box::new(all))
        } else {
            Projections::Separate(Box::new([
                Linear::load(file, &format!("{prefix}.attn_q"), device)?,
                Linear::load(file, &format!("{prefix}.attn_k"), device)?,
                Linear::load(file, &format!("{prefix}.attn_v"), device)?,
            ]))
        };
        let norms = if config.arch == Arch::Lfm2 {
            let eps = config.norm_eps;
            Some((
                Norm::load(file, &format!("{prefix}.attn_q_norm"), eps, device)?,
                Norm::load(file, &format!("{prefix}.attn_k_norm"), eps, device)?,
            ))
        } else {
            None
        };
        Ok(Self {
            projections,
            output: Linear::load(file, &format!("{prefix}.attn_output"), device)?,
            norms,
            heads: config.heads,
            kv_heads,
            head_dim: config.head_dim,
        })
    }

    /// Returns the layer's output and its weights, shaped (heads, to, from).
    fn forward(&self, x: &Tensor, pass: &Pass) -> Result<(Tensor, Tensor)> {
        let Pass {
            rope,
            mask,
            arithmetic: a,
        } = pass;
        let (tokens, _) = x.dims2()?;
        let (q, k, v) = match &self.projections {
            Projections::Separate(parts) => {
                let [q, k, v] = parts.as_ref();
                (q.forward(x, *a)?, k.forward(x, *a)?, v.forward(x, *a)?)
            }
            Projections::Joined(all) => {
                let all = all.forward(x, *a)?;
                let (q, kv) = (self.heads * self.head_dim, self.kv_heads * self.head_dim);
                (
                    all.narrow(1, 0, q)?,
                    all.narrow(1, q, kv)?,
                    all.narrow(1, q + kv, kv)?,
                )
            }
        };
        let split = |t: Tensor, heads: usize| -> Result<Tensor> {
            Ok(t.reshape((tokens, heads, self.head_dim))?
                .transpose(0, 1)?
                .contiguous()?)
        };
        let mut q = split(q, self.heads)?;
        let mut k = split(k, self.kv_heads)?;
        let v = split(v, self.kv_heads)?;
        if let Some((q_norm, k_norm)) = &self.norms {
            q = q_norm.forward(&q)?;
            k = k_norm.forward(&k)?;
        }
        let q = rope.apply(&q)?;
        let k = self.share(&rope.apply(&k)?)?;
        let v = self.share(&v)?;

        let scores = (q.contiguous()?.matmul(&k.transpose(1, 2)?.contiguous()?)?
            / (self.head_dim as f64).sqrt())?;
        let weights = softmax_last_dim(&scores.broadcast_add(mask)?)?;
        let y = weights
            .matmul(&v)?
            .transpose(0, 1)?
            .contiguous()?
            .reshape((tokens, self.heads * self.head_dim))?;
        Ok((self.output.forward(&y, *a)?, weights))
    }

    /// Repeats each key/value head for the query heads that use it.
    fn share(&self, x: &Tensor) -> Result<Tensor> {
        let (kv_heads, tokens, size) = x.dims3()?;
        let repeat = self.heads / kv_heads;
        Ok(x.unsqueeze(1)?
            .expand((kv_heads, repeat, tokens, size))?
            .contiguous()?
            .reshape((self.heads, tokens, size))?)
    }
}

/// LFM2's gated convolution over the last few tokens.
struct ShortConv {
    input: Linear,
    output: Linear,
    kernel: Tensor,
}

impl ShortConv {
    fn load(
        file: &mut GgufFile,
        config: &ModelConfig,
        prefix: &str,
        device: &Device,
    ) -> Result<Self> {
        let kernel = file
            .tensor(&format!("{prefix}.shortconv.conv.weight"), device)?
            .dequantize(device)?
            .to_dtype(DType::F32)?
            .reshape((config.embedding, config.conv_width))?;
        Ok(Self {
            input: Linear::load(file, &format!("{prefix}.shortconv.in_proj"), device)?,
            output: Linear::load(file, &format!("{prefix}.shortconv.out_proj"), device)?,
            kernel,
        })
    }

    fn forward(&self, x: &Tensor, arithmetic: Arithmetic) -> Result<Tensor> {
        let (tokens, size) = x.dims2()?;
        let parts = self.input.forward(x, arithmetic)?.chunk(3, 1)?;
        let [b, c, x] = parts.as_slice() else {
            bail!("The convolution weights do not split into three. The file may be damaged.");
        };
        let gated = (b * x)?;
        let width = self.kernel.dim(1)?;
        // The kernel's last column is for the current token, the ones before it
        // for earlier tokens; before the first token there is nothing.
        let mut sum = Tensor::zeros((tokens, size), DType::F32, gated.device())?;
        for back in 0..width.min(tokens) {
            let past = gated.narrow(0, 0, tokens - back)?;
            let past = past.pad_with_zeros(0, back, 0)?;
            let column = self.kernel.narrow(1, width - 1 - back, 1)?.t()?;
            sum = (sum + past.broadcast_mul(&column)?)?;
        }
        self.output.forward(&(c * sum)?, arithmetic)
    }
}

enum Mixer {
    Attention(Box<Attention>),
    ShortConv(Box<ShortConv>),
}

struct FeedForward {
    /// Absent when the up projection holds both halves (Phi-3).
    gate: Option<Linear>,
    up: Linear,
    down: Linear,
}

impl FeedForward {
    fn load(file: &mut GgufFile, prefix: &str, device: &Device) -> Result<Self> {
        let gate = if file.has(&format!("{prefix}.ffn_gate.weight")) {
            Some(Linear::load(file, &format!("{prefix}.ffn_gate"), device)?)
        } else {
            None
        };
        Ok(Self {
            gate,
            up: Linear::load(file, &format!("{prefix}.ffn_up"), device)?,
            down: Linear::load(file, &format!("{prefix}.ffn_down"), device)?,
        })
    }

    fn forward(&self, x: &Tensor, arithmetic: Arithmetic) -> Result<Tensor> {
        let up = self.up.forward(x, arithmetic)?;
        let (gate, up) = match &self.gate {
            Some(gate) => (gate.forward(x, arithmetic)?, up),
            None => {
                let half = up.dim(D::Minus1)? / 2;
                (up.narrow(1, 0, half)?, up.narrow(1, half, half)?)
            }
        };
        self.down.forward(&(silu(&gate)? * up)?, arithmetic)
    }
}

/// What every layer needs for one pass.
struct Pass {
    rope: Rope,
    mask: Tensor,
    arithmetic: Arithmetic,
}

struct Layer {
    norm: Norm,
    mixer: Mixer,
    ffn_norm: Norm,
    ffn: FeedForward,
}

pub struct Model {
    pub config: ModelConfig,
    file: GgufFile,
    layers: Vec<Layer>,
    norm: Norm,
    output: Linear,
    rope_factors: Vec<f32>,
    device: Device,
}

/// What one pass over the prompt left behind.
pub struct Trace {
    /// Raw scores for the token after the prompt.
    pub logits: Vec<f32>,
    /// Per layer, heads x to x from; `None` for a layer without attention.
    pub attention: Vec<Option<Vec<f32>>>,
    pub arithmetic: Arithmetic,
    /// Per layer, its output for every token.
    states: Vec<Tensor>,
}

impl Model {
    pub fn load(mut file: GgufFile, config: ModelConfig, device: Device) -> Result<Self> {
        let f = &mut file;
        let mut layers = Vec::with_capacity(config.layers);
        for (index, kv_heads) in config.kv_heads.iter().enumerate() {
            let prefix = format!("blk.{index}");
            let eps = config.norm_eps;
            let mixer = if *kv_heads > 0 {
                let attention = Attention::load(f, &config, &prefix, *kv_heads, &device)?;
                Mixer::Attention(Box::new(attention))
            } else {
                Mixer::ShortConv(Box::new(ShortConv::load(f, &config, &prefix, &device)?))
            };
            layers.push(Layer {
                norm: Norm::load(f, &format!("{prefix}.attn_norm"), eps, &device)?,
                mixer,
                ffn_norm: Norm::load(f, &format!("{prefix}.ffn_norm"), eps, &device)?,
                ffn: FeedForward::load(f, &prefix, &device)?,
            });
        }
        let norm = if config.arch == Arch::Lfm2 && f.has("token_embd_norm.weight") {
            "token_embd_norm"
        } else {
            "output_norm"
        };
        let norm = Norm::load(f, norm, config.norm_eps, &device)?;
        let output = Linear::load(f, output_name(f), &device)?;
        let rope_factors = match &config.rope.factors {
            Some(name) => f
                .tensor(name, &Device::Cpu)?
                .dequantize(&Device::Cpu)?
                .flatten_all()?
                .to_vec1::<f32>()?,
            None => Vec::new(),
        };
        Ok(Self {
            config,
            file,
            layers,
            norm,
            output,
            rope_factors,
            device,
        })
    }

    /// Whether any weight matrix is stored with fewer bits than half precision.
    pub fn is_compressed(&self) -> bool {
        self.file
            .content
            .tensor_infos
            .values()
            .any(|info| info.shape.rank() == 2 && rounding_of(info.ggml_dtype).is_some())
    }

    /// Whether the two kinds of arithmetic can give different answers here.
    pub fn rounding_matters(&self) -> bool {
        self.device.is_cpu() && self.is_compressed()
    }

    /// Runs the prompt once. With `keep` false only the final scores are kept.
    pub fn run(&mut self, tokens: &[u32], arithmetic: Arithmetic, keep: bool) -> Result<Trace> {
        self.pass(tokens, arithmetic, keep).context(
            "The model could not be run. Its weights may not fit its description, or memory ran out.",
        )
    }

    fn pass(&mut self, tokens: &[u32], arithmetic: Arithmetic, keep: bool) -> Result<Trace> {
        let count = tokens.len();
        let pass = Pass {
            rope: Rope::new(&self.config.rope, &self.rope_factors, count, &self.device)?,
            mask: causal_mask(count, &self.device)?,
            arithmetic,
        };
        let mut x = self.file.rows("token_embd.weight", tokens, &self.device)?;
        let mut attention = Vec::new();
        let mut states = Vec::new();
        for layer in &self.layers {
            let normed = layer.norm.forward(&x)?;
            let (mixed, weights) = match &layer.mixer {
                Mixer::Attention(a) => {
                    let (y, weights) = a.forward(&normed, &pass)?;
                    (y, Some(weights))
                }
                Mixer::ShortConv(c) => (c.forward(&normed, arithmetic)?, None),
            };
            let middle = (x + mixed)?;
            let fed = layer
                .ffn
                .forward(&layer.ffn_norm.forward(&middle)?, arithmetic)?;
            x = (middle + fed)?;
            if keep {
                attention.push(match weights {
                    Some(w) => Some(w.flatten_all()?.to_vec1::<f32>()?),
                    None => None,
                });
                states.push(x.clone());
            }
        }
        let last = self.scores(&x.narrow(0, count - 1, 1)?, arithmetic)?;
        Ok(Trace {
            logits: last.flatten_all()?.to_vec1::<f32>()?,
            attention,
            arithmetic,
            states,
        })
    }

    /// Reads a layer's output as if it were the last one: the logit lens.
    /// Returns one row of raw scores per token.
    pub fn lens(&self, trace: &Trace, layer: usize) -> Result<Vec<f32>> {
        let state = trace
            .states
            .get(layer)
            .with_context(|| format!("Layer {layer} was not kept in this run."))?;
        let scores = self.scores(state, trace.arithmetic)?;
        Ok(scores.flatten_all()?.to_vec1::<f32>()?)
    }

    fn scores(&self, state: &Tensor, arithmetic: Arithmetic) -> Result<Tensor> {
        self.output.forward(&self.norm.forward(state)?, arithmetic)
    }
}

/// Small models reuse the token table as the output matrix.
pub fn output_name(file: &GgufFile) -> &'static str {
    if file.has("output.weight") {
        "output"
    } else {
        "token_embd"
    }
}

fn causal_mask(tokens: usize, device: &Device) -> Result<Tensor> {
    let mask: Vec<f32> = (0..tokens * tokens)
        .map(|i| {
            let (to, from) = (i / tokens, i % tokens);
            if from > to { f32::NEG_INFINITY } else { 0.0 }
        })
        .collect();
    Ok(Tensor::from_vec(mask, (tokens, tokens), device)?)
}
