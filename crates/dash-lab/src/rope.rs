//! Rotary position embedding, with the variants the supported models use.

use anyhow::{Result, bail};
use candle_core::{D, Device, Tensor};

use crate::config::RopeConfig;

pub struct Rope {
    cos: Tensor,
    sin: Tensor,
    dims: usize,
    magnitude: f64,
    interleaved: bool,
}

impl Rope {
    /// `factors` divides each frequency; empty means no change.
    pub fn new(
        config: &RopeConfig,
        factors: &[f32],
        tokens: usize,
        device: &Device,
    ) -> Result<Self> {
        let pairs = config.dims / 2;
        if !factors.is_empty() && factors.len() != pairs {
            bail!(
                "The file has {} rope factors for {pairs} frequencies. It may be damaged: download it again.",
                factors.len()
            );
        }
        let mut cos = Vec::with_capacity(tokens * pairs);
        let mut sin = Vec::with_capacity(tokens * pairs);
        for position in 0..tokens {
            for pair in 0..pairs {
                let divisor = factors.get(pair).copied().unwrap_or(1.0) as f64;
                let frequency = config.base.powf(-2.0 * pair as f64 / config.dims as f64);
                let angle = position as f64 * frequency / divisor * config.scale;
                cos.push(angle.cos() as f32);
                sin.push(angle.sin() as f32);
            }
        }
        Ok(Self {
            cos: Tensor::from_vec(cos, (tokens, pairs), device)?,
            sin: Tensor::from_vec(sin, (tokens, pairs), device)?,
            dims: config.dims,
            magnitude: config.magnitude,
            interleaved: config.interleaved,
        })
    }

    /// Rotates a tensor of shape (heads, tokens, head size).
    pub fn apply(&self, x: &Tensor) -> Result<Tensor> {
        let size = x.dim(D::Minus1)?;
        let turned = x
            .narrow(D::Minus1, 0, self.dims)?
            .unsqueeze(0)?
            .contiguous()?;
        let turned = if self.interleaved {
            candle_nn::rotary_emb::rope_i(&turned, &self.cos, &self.sin)?
        } else {
            candle_nn::rotary_emb::rope(&turned, &self.cos, &self.sin)?
        };
        let turned = (turned.squeeze(0)? * self.magnitude)?;
        if self.dims == size {
            return Ok(turned);
        }
        let rest = x.narrow(D::Minus1, self.dims, size - self.dims)?;
        Ok(Tensor::cat(&[&turned, &rest], D::Minus1)?)
    }
}
