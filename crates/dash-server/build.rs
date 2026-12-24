//! Lists the built page (`crates/dash-ui/dist`) so it can be compiled in. Without it the program still builds, and says
//! on `/` that it has no page.
use std::{env, fs, io, path::Path};

fn add(dir: &Path, under: &str, out: &mut String) -> io::Result<()> {
    let mut entries: Vec<_> = fs::read_dir(dir)?.collect::<Result<_, _>>()?;
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = format!("{under}{}", e.file_name().to_string_lossy());
        if e.path().is_dir() {
            add(&e.path(), &format!("{name}/"), out)?;
        } else {
            out.push_str(&format!(
                "    ({name:?}, include_bytes!({:?})),\n",
                e.path()
            ));
        }
    }
    Ok(())
}

fn main() -> io::Result<()> {
    let here = env::var("CARGO_MANIFEST_DIR").map_err(io::Error::other)?;
    let ui = Path::new(&here).join("../dash-ui");
    let dist = ui.join("dist");
    // The folder above is watched too, so a page that appears later is noticed.
    println!(
        "cargo:rerun-if-changed={}",
        if dist.is_dir() { &dist } else { &ui }.display()
    );
    println!("cargo:rerun-if-changed=build.rs");
    let mut files = String::new();
    if dist.is_dir() {
        add(&std::path::absolute(&dist)?, "", &mut files)?;
    }
    let out = env::var("OUT_DIR").map_err(io::Error::other)?;
    fs::write(
        Path::new(&out).join("page.rs"),
        format!("pub static FILES: &[(&str, &[u8])] = &[\n{files}];\n"),
    )
}
