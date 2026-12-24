//! A llama-server of our own, started for one question and always stopped.
//!
//! llama.cpp's answers for compressed models move with its settings, so this
//! one runs with the settings that dash-lab can follow most closely.

use std::io::{BufRead, BufReader, Read};
use std::net::TcpListener;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, Once, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

use crate::check::Reference;
use crate::server::Server;

/// The processor only, and no rounding in the attention cache.
const SETTINGS: [&str; 15] = [
    "-ngl",
    "0",
    "-dev",
    "none",
    "-ctk",
    "f32",
    "-ctv",
    "f32",
    "-fa",
    "off",
    "-fit",
    "off",
    "-np",
    "1",
    "--no-warmup",
];
const LOAD_LIMIT: Duration = Duration::from_secs(900);
/// Lines of the server's own output kept to explain a failure.
const KEPT_LINES: usize = 40;
/// Room for a prompt given as text, whose length in tokens is not known yet.
const MOST_FOR_TEXT: usize = 4096;

/// The running child, where the Ctrl+C handler can reach it.
static CHILD: Mutex<Option<Child>> = Mutex::new(None);

pub struct Engine {
    server: Server,
    model: String,
}

impl Engine {
    /// Starts `program` on a free local port and waits until it can answer.
    /// Only one engine can run at a time.
    pub fn start(program: &Path, model: &Path, context: usize) -> Result<Self> {
        stop_on_interrupt()?;
        let port = TcpListener::bind("127.0.0.1:0")
            .and_then(|l| l.local_addr())
            .context("No free local port was found for llama-server. Try again.")?
            .port();
        // Tells our server from any other that might take the port first.
        let name = format!("dash-lab-{}-{port}", std::process::id());
        let mut command = Command::new(program);
        command
            .args(["--host", "127.0.0.1", "--port", &port.to_string()])
            .args(["--alias", &name, "-c", &context.to_string()])
            .args(SETTINGS)
            .arg("-m")
            .arg(model)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        // The user's own settings for llama-server must not change the answer.
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("LLAMA_") {
                command.env_remove(key);
            }
        }

        let output = {
            let mut slot = running();
            if slot.is_some() {
                bail!(
                    "A llama-server of dash-lab's own is already running. Wait for it to finish."
                );
            }
            let mut child = tie::spawn(&mut command).with_context(|| {
                format!(
                    "Cannot start {}. Check that --engine names the llama-server program.",
                    program.display()
                )
            })?;
            let output = child.stderr.take();
            *slot = Some(child);
            output
        };
        // From here on, dropping the engine stops the child.
        let engine = Self {
            server: Server::new(&format!("http://127.0.0.1:{port}"), None)?,
            model: model
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
        };
        let lines = collect(output);
        engine.wait(&name, &lines)?;
        Ok(engine)
    }

    fn wait(&self, name: &str, lines: &Mutex<Vec<String>>) -> Result<()> {
        let since = Instant::now();
        loop {
            let ended = match running().as_mut() {
                Some(child) => child.try_wait()?,
                None => bail!("llama-server was stopped before it could answer."),
            };
            if let Some(status) = ended {
                // The last lines may still be on their way.
                std::thread::sleep(Duration::from_millis(100));
                bail!(
                    "llama-server stopped before it could answer ({status}). Check that --engine names llama-server and that it can load this model. It said: {}",
                    explanation(&lines.lock().unwrap_or_else(PoisonError::into_inner))
                );
            }
            if self.server.is_ready_as(name) {
                return Ok(());
            }
            if since.elapsed() > LOAD_LIMIT {
                bail!(
                    "llama-server did not finish loading within {} minutes, so it was stopped. Check that the model fits in memory.",
                    LOAD_LIMIT.as_secs() / 60
                );
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    pub fn tokenize(&self, prompt: &str) -> Result<Vec<u32>> {
        self.server.tokenize(prompt)
    }

    pub fn reference(&self, tokens: &[u32]) -> Result<Reference> {
        Ok(Reference {
            model: Some(self.model.clone()),
            ..self.server.reference(tokens)?
        })
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        stop(&mut running());
    }
}

/// Context size for a prompt: small, since a full-precision cache for all that
/// a large model can read would take many gigabytes.
pub fn context_for(tokens: &[u32], prompt: Option<&str>) -> usize {
    let most = match prompt {
        // A token holds at least one byte.
        Some(text) => (text.len() + 8).min(MOST_FOR_TEXT),
        None => tokens.len() + 8,
    };
    most.next_multiple_of(256).max(512)
}

fn running() -> MutexGuard<'static, Option<Child>> {
    CHILD.lock().unwrap_or_else(PoisonError::into_inner)
}

fn stop(slot: &mut Option<Child>) {
    if let Some(mut child) = slot.take() {
        let _ = child.kill();
        let _ = child.wait();
    }
}

fn stop_on_interrupt() -> Result<()> {
    static ONCE: Once = Once::new();
    let mut result = Ok(());
    ONCE.call_once(|| {
        result = ctrlc::set_handler(|| {
            // Held until the exit, so that no new child can start meanwhile.
            let mut slot = running();
            stop(&mut slot);
            std::process::exit(130);
        });
    });
    result.context("Ctrl+C could not be watched, so llama-server was not started.")
}

/// Reads the output all the time: a full pipe would stop the server.
fn collect(output: Option<impl Read + Send + 'static>) -> Arc<Mutex<Vec<String>>> {
    let lines = Arc::new(Mutex::new(Vec::new()));
    if let Some(output) = output {
        let kept = lines.clone();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(output);
            let mut line = Vec::new();
            while matches!(reader.read_until(b'\n', &mut line), Ok(n) if n > 0) {
                let text = String::from_utf8_lossy(&line).trim().to_string();
                line.clear();
                if !text.is_empty() {
                    let mut kept = kept.lock().unwrap_or_else(PoisonError::into_inner);
                    if kept.len() == KEPT_LINES {
                        kept.remove(0);
                    }
                    kept.push(text);
                }
            }
        });
    }
    lines
}

/// The first line that names an error, or else the last one.
fn explanation(lines: &[String]) -> &str {
    lines
        .iter()
        .find(|l| l.to_lowercase().contains("error"))
        .or(lines.last())
        .map_or("nothing", String::as_str)
}

/// Ties the child's life to ours, for when dash-lab itself is killed and can
/// no longer stop it.
#[cfg(target_os = "linux")]
mod tie {
    use std::os::unix::process::CommandExt;
    use std::process::{Child, Command};

    pub fn spawn(command: &mut Command) -> std::io::Result<Child> {
        // SAFETY: prctl is a plain system call, allowed between fork and exec.
        unsafe {
            command.pre_exec(|| {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) == 0 {
                    Ok(())
                } else {
                    Err(std::io::Error::last_os_error())
                }
            });
        }
        command.spawn()
    }
}

#[cfg(windows)]
mod tie {
    use std::os::windows::io::AsRawHandle;
    use std::process::{Child, Command};
    use std::ptr::null;

    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject,
    };

    /// Without the job the child is still stopped on every ordinary way out, so
    /// a failure here is not an error.
    pub fn spawn(command: &mut Command) -> std::io::Result<Child> {
        let child = command.spawn()?;
        // SAFETY: the structure is plain data for which zero is valid, its size
        // is passed with it, and both handles are open. The job handle is left
        // open on purpose: Windows closes it when dash-lab ends, however that
        // happens, and then ends the child.
        unsafe {
            let job = CreateJobObjectW(null(), null());
            if !job.is_null() {
                let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                SetInformationJobObject(
                    job,
                    JobObjectExtendedLimitInformation,
                    (&raw const limits).cast(),
                    size_of_val(&limits) as u32,
                );
                AssignProcessToJobObject(job, child.as_raw_handle());
            }
        }
        Ok(child)
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
mod tie {
    use std::process::{Child, Command};

    pub fn spawn(command: &mut Command) -> std::io::Result<Child> {
        command.spawn()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_context_fits_the_prompt() {
        assert_eq!(context_for(&[1; 24], None), 512);
        assert_eq!(context_for(&[1; 600], None), 768);
        assert_eq!(context_for(&[], Some("short")), 512);
        assert_eq!(context_for(&[], Some(&"x".repeat(100_000))), MOST_FOR_TEXT);
    }
}
