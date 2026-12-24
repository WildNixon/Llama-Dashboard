//! How much memory a run takes, worked out before the weights are read.

use anyhow::{Result, bail};
use candle_core::quantized::GgmlDType;
use sysinfo::System;

use crate::config::ModelConfig;
use crate::gguf::{GgufFile, stored_bytes};
use crate::model::output_name;

#[derive(Debug, Clone, Copy)]
pub struct Needs {
    pub weights: u64,
    pub work: u64,
}

impl Needs {
    pub fn total(&self) -> u64 {
        self.weights + self.work
    }
}

/// `draw` adds what is kept for the pictures. On a graphics card (`card`)
/// Candle turns half-precision weights into full precision.
pub fn needs(
    file: &GgufFile,
    config: &ModelConfig,
    tokens: usize,
    draw: bool,
    card: bool,
) -> Needs {
    const FLOAT: u64 = 4;
    let output = format!("{}.weight", output_name(file));
    let mut weights = 0;
    let mut largest = 0;
    for (name, info) in &file.content.tensor_infos {
        // Only the prompt's rows of the token table are read.
        if name == "token_embd.weight" && output != *name {
            continue;
        }
        let elements = info.shape.elem_count();
        let unpacked = elements as u64 * FLOAT;
        weights += match info.ggml_dtype {
            GgmlDType::F16 | GgmlDType::BF16 if card => unpacked,
            packed => stored_bytes(packed, elements),
        };
        largest = largest.max(unpacked);
    }

    let t = tokens as u64;
    let one_layer_attention = config.heads as u64 * t * t * FLOAT;
    let state = t * config.embedding as u64 * FLOAT;
    // Scores, mask, softmax and copies of one layer; 16 covers the feed-forward.
    let mut work = 4 * one_layer_attention + 16 * state;
    if draw {
        work += config.attention_layers() as u64 * one_layer_attention;
        work += config.layers as u64 * state;
        work += 3 * t * config.vocab as u64 * FLOAT;
    }
    // One matrix at a time is unpacked to full precision.
    Needs {
        weights,
        work: work + largest,
    }
}

pub fn free_on_this_machine() -> u64 {
    let mut system = System::new();
    system.refresh_memory();
    system.available_memory()
}

/// Free memory of the first graphics card, as its driver reports it.
#[cfg(feature = "cuda")]
pub fn free_on_the_card() -> Option<u64> {
    let output = std::process::Command::new("nvidia-smi")
        .args([
            "-i",
            "0",
            "--query-gpu=memory.free",
            "--format=csv,noheader,nounits",
        ])
        .output()
        .ok()?;
    let mib: u64 = String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse()
        .ok()?;
    Some(mib << 20)
}

pub fn ensure_fits(needs: &Needs, free: u64, place: &str) -> Result<()> {
    if needs.total() > free {
        bail!(
            "This needs about {} but only {} is free {place}. Close other programs, unload models, or choose a smaller or more compressed file.",
            amount(needs.total()),
            amount(free)
        );
    }
    Ok(())
}

/// Gigabytes, or megabytes for small amounts.
pub fn amount(bytes: u64) -> String {
    let megabytes = bytes as f64 / (1u64 << 20) as f64;
    if megabytes < 1000.0 {
        format!("{megabytes:.0} MB")
    } else {
        format!("{:.2} GB", megabytes / 1024.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn too_little_memory_stops_with_both_numbers() {
        let needs = Needs {
            weights: 5 << 30,
            work: 1 << 30,
        };
        ensure_fits(&needs, 6 << 30, "on this machine").unwrap();
        let error = ensure_fits(&needs, 4 << 30, "on this machine")
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("6.00 GB") && error.contains("4.00 GB"),
            "{error}"
        );
    }
}
