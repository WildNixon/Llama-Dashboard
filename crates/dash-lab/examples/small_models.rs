//! Writes the small random models the tests use: `small_models FOLDER`.

#[path = "../tests/common/mod.rs"]
mod common;

fn main() {
    let Some(dir) = std::env::args_os().nth(1) else {
        eprintln!("Give the folder to write to.");
        std::process::exit(2);
    };
    let dir = std::path::PathBuf::from(dir);
    if let Err(e) = std::fs::create_dir_all(&dir) {
        eprintln!("Cannot create {}: {e}", dir.display());
        std::process::exit(1);
    }
    for name in common::ALL {
        for weights in [common::Weights::Full, common::Weights::Packed] {
            println!("{}", common::write(name, weights, &dir).display());
        }
    }
}
