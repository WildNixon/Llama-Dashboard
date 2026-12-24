//! What the file says about the model, and the refusals that follow from it.

use anyhow::{Result, anyhow, bail};

use crate::gguf::GgufFile;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arch {
    /// Llama 2 and 3, and the Mistral models that use the same code in llama.cpp.
    Llama,
    Qwen2,
    Phi3,
    Lfm2,
}

const SUPPORTED: [(&str, Arch); 4] = [
    ("llama", Arch::Llama),
    ("qwen2", Arch::Qwen2),
    ("phi3", Arch::Phi3),
    ("lfm2", Arch::Lfm2),
];

pub fn is_supported(name: &str) -> bool {
    SUPPORTED.iter().any(|(known, _)| *known == name)
}

pub fn unsupported(name: &str) -> anyhow::Error {
    let friendly = match name {
        "gemma4" => "Gemma 4 (gemma4)",
        "qwen35" => "Qwen3.5 (qwen35)",
        "qwen35moe" => "Qwen3.5 MoE (qwen35moe)",
        other => other,
    };
    anyhow!(
        "dash-lab does not support the architecture {friendly}, so nothing was loaded or drawn. It supports llama (Llama and Mistral), qwen2 (Qwen2 and Qwen2.5), phi3 (Phi-3 and Phi-4-mini) and lfm2 (LFM2): choose a model of one of these."
    )
}

#[derive(Debug, Clone)]
pub struct ModelConfig {
    pub arch: Arch,
    pub arch_name: String,
    pub layers: usize,
    pub heads: usize,
    /// Key and value heads per layer. Zero marks a layer without attention.
    pub kv_heads: Vec<usize>,
    pub head_dim: usize,
    pub embedding: usize,
    pub vocab: usize,
    pub context: usize,
    pub norm_eps: f32,
    pub rope: RopeConfig,
    /// Width of the short convolution in LFM2; zero elsewhere.
    pub conv_width: usize,
}

#[derive(Debug, Clone)]
pub struct RopeConfig {
    /// How many of a head's numbers are rotated; the rest pass unchanged.
    pub dims: usize,
    pub base: f64,
    pub scale: f64,
    /// Multiplies the rotated numbers (LongRoPE).
    pub magnitude: f64,
    /// Rotated pairs lie side by side (Llama) or half a head apart (the others).
    pub interleaved: bool,
    /// Name of a tensor with one divisor per frequency.
    pub factors: Option<String>,
}

impl ModelConfig {
    /// `server_context` is the context size llama.cpp ran with. LongRoPE models
    /// switch to other frequencies past their original context.
    pub fn read(file: &GgufFile, server_context: Option<usize>) -> Result<Self> {
        let name = file.architecture()?.to_string();
        let Some((_, arch)) = SUPPORTED.iter().find(|(known, _)| *known == name) else {
            return Err(unsupported(&name));
        };
        let arch = *arch;
        if file.number("split.count").unwrap_or(1) > 1 {
            bail!(
                "This model is split over several files, which dash-lab cannot read. Join them first with llama-gguf-split --merge."
            );
        }
        let need = |key: &str| {
            file.number(&format!("{name}.{key}"))
                .filter(|v| *v > 0)
                .ok_or_else(|| {
                    anyhow!(
                        "The file does not give {name}.{key}. It may be damaged or not a complete model: download it again."
                    )
                })
        };
        if file
            .number(&format!("{name}.expert_count"))
            .is_some_and(|n| n > 0)
        {
            bail!(
                "This {name} model is a mixture of experts, which dash-lab does not support. Choose a model without experts."
            );
        }

        let layers = need("block_count")?;
        let embedding = need("embedding_length")?;
        let context = need("context_length")?;
        if layers > 1024 {
            bail!(
                "The file claims {layers} layers, which cannot be right. It may be damaged: download it again."
            );
        }
        let heads = one_value(
            file.per_layer(&format!("{name}.attention.head_count"), layers)?,
            &format!("{name}.attention.head_count"),
        )?;
        // Mistral-Nemo has heads of 128 where embedding / heads gives 160.
        let head_dim = match file.number(&format!("{name}.attention.key_length")) {
            Some(size) if size > 0 => size,
            _ => embedding / heads,
        };
        if let Some(value) = file.number(&format!("{name}.attention.value_length"))
            && value != head_dim
        {
            bail!(
                "This model has keys of {head_dim} numbers and values of {value}. dash-lab supports only equal sizes."
            );
        }
        let kv_heads = file
            .per_layer(&format!("{name}.attention.head_count_kv"), layers)?
            .unwrap_or_else(|| vec![heads; layers]);
        for (layer, kv) in kv_heads.iter().enumerate() {
            let conv_layer = *kv == 0 && arch == Arch::Lfm2;
            if !conv_layer && (*kv == 0 || !heads.is_multiple_of(*kv)) {
                bail!(
                    "Layer {layer} has {heads} heads and {kv} key/value heads, which do not divide. The file may be damaged."
                );
            }
        }
        if arch == Arch::Lfm2 && file.number("lfm2.attention.sliding_window").unwrap_or(0) > 0 {
            bail!(
                "This LFM2 model uses a sliding attention window, which dash-lab does not support."
            );
        }
        let norm_eps = file
            .real(&format!("{name}.attention.layer_norm_rms_epsilon"))
            .ok_or_else(|| anyhow!("The file does not give {name}.attention.layer_norm_rms_epsilon. It may be damaged."))?;
        let rope = read_rope(file, arch, &name, head_dim, context, server_context)?;
        let vocab = match file.shape("token_embd.weight")? {
            [vocab, width] if *width == embedding => *vocab,
            other => bail!(
                "The token table has shape {other:?} but the model's width is {embedding}. The file may be damaged."
            ),
        };

        Ok(Self {
            arch,
            layers,
            heads,
            kv_heads,
            head_dim,
            embedding,
            vocab,
            context,
            norm_eps: norm_eps as f32,
            rope,
            conv_width: if arch == Arch::Lfm2 {
                need("shortconv.l_cache")?
            } else {
                0
            },
            arch_name: name,
        })
    }

    pub fn attention_layers(&self) -> usize {
        self.kv_heads.iter().filter(|kv| **kv > 0).count()
    }
}

fn one_value(values: Option<Vec<usize>>, key: &str) -> Result<usize> {
    match values.as_deref() {
        Some([first, rest @ ..]) if *first > 0 && rest.iter().all(|v| v == first) => Ok(*first),
        Some(_) => bail!("dash-lab supports only models with the same {key} in every layer."),
        None => bail!("The file does not give {key}. It may be damaged: download it again."),
    }
}

fn read_rope(
    file: &GgufFile,
    arch: Arch,
    name: &str,
    head_dim: usize,
    context: usize,
    server_context: Option<usize>,
) -> Result<RopeConfig> {
    let dims = file
        .number(&format!("{name}.rope.dimension_count"))
        .unwrap_or(head_dim);
    if dims == 0 || dims > head_dim || !dims.is_multiple_of(2) {
        bail!(
            "The model rotates {dims} of a head's {head_dim} numbers, which cannot be right. The file may be damaged."
        );
    }
    let scaling = file
        .text(&format!("{name}.rope.scaling.type"))
        .unwrap_or("linear");
    if !matches!(scaling, "none" | "linear" | "longrope") {
        bail!(
            "This model stretches its context with the method {scaling}, which dash-lab does not support."
        );
    }
    let factor = file
        .real(&format!("{name}.rope.scaling.factor"))
        .or_else(|| file.real(&format!("{name}.rope.scale_linear")))
        .filter(|f| *f != 0.0 && scaling != "none")
        .unwrap_or(1.0);

    // The same choice as llama_model::get_rope_factors in llama.cpp.
    let long_and_short = arch == Arch::Phi3 || (arch == Arch::Llama && scaling == "longrope");
    let factors = if arch == Arch::Llama && scaling != "longrope" {
        Some("rope_freqs.weight")
    } else if long_and_short {
        let original = file
            .number(&format!("{name}.rope.scaling.original_context_length"))
            .unwrap_or(context);
        if server_context.unwrap_or(original) > original {
            Some("rope_factors_long.weight")
        } else {
            Some("rope_factors_short.weight")
        }
    } else {
        None
    };
    Ok(RopeConfig {
        dims,
        base: file
            .real(&format!("{name}.rope.freq_base"))
            .unwrap_or(10_000.0),
        scale: 1.0 / factor,
        magnitude: file
            .real(&format!("{name}.rope.scaling.attn_factor"))
            .unwrap_or(1.0),
        interleaved: arch == Arch::Llama,
        factors: factors.filter(|f| file.has(f)).map(str::to_string),
    })
}
