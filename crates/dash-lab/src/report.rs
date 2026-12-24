//! `lab.json` and `lab.html`.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use serde_json::json;

use crate::check::{Comparison, Reference, log_softmax, top};
use crate::config::ModelConfig;
use crate::model::{Arithmetic, Model, Trace};
use crate::vocab::Vocab;

/// Attention values one page may hold: 32 layers of 32 heads over 209 tokens.
const MAX_VALUES: usize = 45_000_000;
/// The heatmap and the lens table stop being readable well before this.
const MAX_TOKENS: usize = 512;
/// Predictions kept for each layer and token.
const LENS_CHOICES: usize = 5;

const PAGE: &str = include_str!("page.html");

/// Refuses prompts whose page would freeze a browser.
pub fn ensure_drawable(config: &ModelConfig, tokens: usize) -> Result<()> {
    let layers = config.attention_layers();
    let grids = (layers * config.heads).max(1);
    let limit = (MAX_VALUES / grids).isqrt().clamp(1, MAX_TOKENS);
    if tokens > limit {
        bail!(
            "The prompt has {tokens} tokens, but with {layers} attention layers of {} heads at most {limit} can be drawn. Use a shorter prompt.",
            config.heads
        );
    }
    Ok(())
}

pub struct Report<'a> {
    pub config: &'a ModelConfig,
    pub file_name: String,
    pub tokens: &'a [u32],
    pub vocab: &'a Vocab,
    pub trace: &'a Trace,
    pub comparison: &'a Comparison,
    pub reference: &'a Reference,
    pub lens: Vec<Vec<Vec<Choice>>>,
}

/// One prediction read from a layer's output.
pub struct Choice {
    pub token: u32,
    pub p: f64,
}

pub fn describe(arithmetic: Arithmetic) -> &'static str {
    match arithmetic {
        Arithmetic::Full => "full precision",
        Arithmetic::Rounded => "with llama.cpp's 8-bit rounding on a processor",
    }
}

/// The logit lens: layer, token, best predictions.
pub fn lens(model: &Model, trace: &Trace) -> Result<Vec<Vec<Vec<Choice>>>> {
    (0..model.config.layers)
        .map(|layer| {
            let scores = model.lens(trace, layer)?;
            Ok(scores
                .chunks_exact(model.config.vocab)
                .map(|row| {
                    top(&log_softmax(row), LENS_CHOICES)
                        .into_iter()
                        .map(|(token, logprob)| Choice {
                            token,
                            p: logprob.exp(),
                        })
                        .collect()
                })
                .collect())
        })
        .collect()
}

/// Spread of one row of attention: 0 when a head looks at one token only,
/// log2(n) when it looks at n tokens alike.
pub fn entropy_bits(row: &[f32]) -> f64 {
    let sum: f64 = row
        .iter()
        .filter(|p| **p > 0.0)
        .map(|p| *p as f64 * (*p as f64).log2())
        .sum();
    // `0.0 -` rather than a minus sign, which would print "-0".
    0.0 - sum
}

impl Report<'_> {
    /// Writes both files and returns their paths.
    pub fn write(&self, dir: &Path) -> Result<(PathBuf, PathBuf)> {
        std::fs::create_dir_all(dir).with_context(|| {
            format!(
                "Cannot create the folder {}. Choose another --out.",
                dir.display()
            )
        })?;
        let json = dir.join("lab.json");
        let html = dir.join("lab.html");
        write_whole(&json, |out| self.write_json(out))?;
        write_whole(&html, |out| {
            out.write_all(self.html()?.as_bytes()).map_err(Into::into)
        })?;
        Ok((json, html))
    }

    fn rows<'b>(&self, weights: &'b [f32], head: usize) -> impl Iterator<Item = &'b [f32]> {
        let n = self.tokens.len();
        weights[head * n * n..(head + 1) * n * n].chunks_exact(n)
    }

    fn texts(&self) -> Vec<String> {
        self.tokens.iter().map(|t| self.vocab.text(*t)).collect()
    }

    /// Written piece by piece: the attention of a large model is hundreds of
    /// megabytes as text.
    fn write_json(&self, out: &mut dyn Write) -> Result<()> {
        write!(
            out,
            "{{\"model\":{},\"architecture\":{},\"layers\":{},\"heads\":{},\"tokens\":{},\"token_texts\":{},\"arithmetic\":{},\"check\":{},",
            json!(self.file_name),
            json!(self.config.arch_name),
            self.config.layers,
            self.config.heads,
            json!(self.tokens),
            json!(self.texts()),
            json!(self.trace.arithmetic),
            serde_json::to_string(self.comparison)?
        )?;
        write!(out, "\"attention\":[")?;
        for (layer, weights) in self.trace.attention.iter().enumerate() {
            comma(out, layer)?;
            write!(out, "[")?;
            if let Some(weights) = weights {
                for head in 0..self.config.heads {
                    comma(out, head)?;
                    write!(out, "[")?;
                    for (to, row) in self.rows(weights, head).enumerate() {
                        comma(out, to)?;
                        write!(out, "[")?;
                        for (from, value) in row.iter().enumerate() {
                            comma(out, from)?;
                            out.write_all(short(*value as f64, 6).as_bytes())?;
                        }
                        write!(out, "]")?;
                    }
                    write!(out, "]")?;
                }
            }
            write!(out, "]")?;
        }
        let lens: Vec<Vec<Vec<_>>> = self
            .lens
            .iter()
            .map(|layer| {
                layer
                    .iter()
                    .map(|choices| {
                        choices
                            .iter()
                            .map(|c| json!({"token": c.token, "text": self.vocab.text(c.token), "p": c.p}))
                            .collect()
                    })
                    .collect()
            })
            .collect();
        write!(
            out,
            "],\"entropy_bits\":{},\"lens\":{}}}",
            json!(self.entropy()),
            serde_json::to_string(&lens)?
        )?;
        Ok(())
    }

    /// Layer, head, token; empty for a layer without attention.
    fn entropy(&self) -> Vec<Vec<Vec<f64>>> {
        self.trace
            .attention
            .iter()
            .map(|weights| match weights {
                None => Vec::new(),
                Some(weights) => (0..self.config.heads)
                    .map(|head| self.rows(weights, head).map(entropy_bits).collect())
                    .collect(),
            })
            .collect()
    }

    fn html(&self) -> Result<String> {
        let mut texts = BTreeMap::new();
        for choice in self.lens.iter().flatten().flatten() {
            texts
                .entry(choice.token)
                .or_insert_with(|| self.vocab.text(choice.token));
        }
        for row in &self.comparison.rows {
            texts
                .entry(row.token)
                .or_insert_with(|| self.vocab.text(row.token));
        }
        let hundredths = |v: f64| (v * 100.0).round() as i64;
        let entropy: Vec<Vec<Vec<i64>>> = self
            .entropy()
            .into_iter()
            .map(|layer| {
                layer
                    .into_iter()
                    .map(|head| head.into_iter().map(hundredths).collect())
                    .collect()
            })
            .collect();
        let lens: Vec<Vec<Vec<(u32, i64)>>> = self
            .lens
            .iter()
            .map(|layer| {
                layer
                    .iter()
                    .map(|choices| {
                        choices
                            .iter()
                            .map(|c| (c.token, (c.p * 10_000.0).round() as i64))
                            .collect()
                    })
                    .collect()
            })
            .collect();
        let data = json!({
            "model": self.file_name,
            "architecture": self.config.arch_name,
            "layers": self.config.layers,
            "heads": self.config.heads,
            "tokens": self.tokens,
            "token_texts": self.texts(),
            "texts": texts,
            "arithmetic": describe(self.trace.arithmetic),
            "check": self.comparison,
            "reference_model": self.reference.model,
            "reference_build": self.reference.build,
            "entropy": entropy,
            "lens": lens,
        });
        let mut blocks = format!(
            "<script type=\"application/json\" id=\"data\">{}</script>\n",
            inside_script(&data.to_string())
        );
        // One block per layer, so the browser unpacks only the layer on show.
        for (layer, weights) in self.trace.attention.iter().enumerate() {
            if let Some(weights) = weights {
                blocks.push_str(&format!(
                    "<script type=\"text/plain\" id=\"attention-{layer}\">{}</script>\n",
                    BASE64_STANDARD.encode(self.packed(weights))
                ));
            }
        }
        let title = escape(&self.file_name);
        Ok(PAGE
            .replacen("{{TITLE}}", &title, 1)
            .replacen("{{DATA}}", &blocks, 1))
    }

    /// One byte per value, only up to the token itself since the rest is zero.
    /// The square root keeps small values apart: the error stays under 0.004.
    fn packed(&self, weights: &[f32]) -> Vec<u8> {
        let n = self.tokens.len();
        let mut bytes = Vec::with_capacity(self.config.heads * n * (n + 1) / 2);
        for head in 0..self.config.heads {
            for (to, row) in self.rows(weights, head).enumerate() {
                bytes.extend(
                    row[..=to]
                        .iter()
                        .map(|v| (v.clamp(0.0, 1.0).sqrt() * 255.0).round() as u8),
                );
            }
        }
        bytes
    }
}

fn comma(out: &mut dyn Write, index: usize) -> std::io::Result<()> {
    if index > 0 {
        out.write_all(b",")
    } else {
        Ok(())
    }
}

/// A number without needless zeros.
fn short(value: f64, places: usize) -> String {
    let text = format!("{value:.places$}");
    if !text.contains('.') {
        return text;
    }
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn inside_script(json: &str) -> String {
    json.replace('<', "\\u003c")
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Writes beside the target and then renames, so a failed run never leaves
/// half a file under the real name.
fn write_whole(path: &Path, fill: impl FnOnce(&mut dyn Write) -> Result<()>) -> Result<()> {
    let part = path.with_extension("part");
    let done: Result<()> = (|| {
        let mut out = BufWriter::new(File::create(&part)?);
        fill(&mut out)?;
        out.flush()?;
        drop(out);
        std::fs::rename(&part, path)?;
        Ok(())
    })();
    if done.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    done.with_context(|| {
        format!(
            "Cannot write {}. Check that the folder can be written to and the disk is not full.",
            path.display()
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entropy_is_the_number_of_even_choices_in_bits() {
        assert_eq!(entropy_bits(&[1.0, 0.0, 0.0]), 0.0);
        assert!((entropy_bits(&[0.25; 4]) - 2.0).abs() < 1e-9);
        assert_eq!(format!("{}", entropy_bits(&[1.0])), "0");
    }

    #[test]
    fn numbers_are_short() {
        assert_eq!(short(0.0, 6), "0");
        assert_eq!(short(1.0, 6), "1");
        assert_eq!(short(0.0125, 6), "0.0125");
        assert_eq!(short(10.0, 0), "10");
    }

    #[test]
    fn token_text_cannot_end_the_script() {
        let packed = inside_script(&json!("</script><b>").to_string());
        assert!(!packed.contains('<'));
        assert_eq!(
            serde_json::from_str::<String>(&packed).unwrap(),
            "</script><b>"
        );
    }
}
