//! Independent readers. Each does one pass at a time and writes what it found into `Live`.
mod hardware;
pub(crate) mod models;
mod processes;
mod watched;
