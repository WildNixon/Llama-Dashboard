//! dash-lab replays a prompt through a GGUF model on Candle and shows what
//! happened inside: attention, attention entropy and the logit lens.
//!
//! It draws nothing until its own predictions match those of llama.cpp for the
//! same tokens. Without that check a wrong rope setting or head size would
//! still give a picture that looks convincing.

pub mod check;
pub mod config;
pub mod engine;
pub mod gguf;
pub mod memory;
pub mod model;
pub mod report;
pub mod rope;
pub mod server;
pub mod vocab;
