/// Context size to start llama-server with. The long Phi-3 factors apply only
/// past the original context of 1024.
pub fn server_context(name: &str) -> usize {
    if name == "phi3-long" { 2048 } else { 512 }
}
