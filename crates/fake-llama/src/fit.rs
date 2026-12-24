//! `llama-fit-params -fitp on`: one line for each device, then the machine's own memory.
use crate::{
    args::{self, Options},
    config::Config,
};

pub fn wanted(exe: &str, options: &Options) -> bool {
    let name = std::path::Path::new(exe)
        .file_stem()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    name.contains("fit-params") || args::text(options, "fit-print").is_some_and(|v| v == "on")
}

pub fn run(options: &Options) -> i32 {
    let path = args::text(options, "model").unwrap_or_default();
    eprintln!(
        "0.00.001.000 I llama_fit_params: printing estimated memory in MiB to stdout (device, model, context, compute) ...",
    );
    let Ok(file) = std::fs::metadata(path) else {
        eprintln!(
            "E gguf_init_from_file: failed to open GGUF file '{path}' (No such file or directory)"
        );
        return 1;
    };
    std::thread::sleep(std::time::Duration::from_millis(Config::read().fit_ms));
    let model = file.len() / 1024 / 1024;
    let context = args::number(options, "ctx-size").unwrap_or(0).max(0) / 32;
    if args::number(options, "n-gpu-layers") == Some(0) {
        println!("Host {model} {context} 100 ");
    } else {
        println!("CUDA0 {model} {context} 100 ");
        println!("Host 0 0 0 ");
    }
    0
}
