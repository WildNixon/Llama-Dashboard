//! Talking to llama.cpp: HTTP client, log reader, presets, fit estimates. No shared state, no database, no Windows calls.
pub mod client;
pub mod fit;
pub mod ini;
pub mod log;
