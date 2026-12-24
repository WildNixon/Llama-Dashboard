//! What one line of llama-server's log says, for b9524 and b13681.

/// One line taken apart: `[port] M.SS.mmm.uuu L text`. The port is there when a router passes on a model's output.
pub struct Line<'a> {
    pub port: Option<u16>,
    /// Seconds since that process started.
    pub clock: Option<f64>,
    pub text: &'a str,
}

#[derive(Debug, PartialEq)]
pub enum Said<'a> {
    /// Our own line before a server start, with its local time.
    Start(&'a str),
    Spawn {
        model: &'a str,
        port: u16,
    },
    Exited {
        model: &'a str,
        status: i64,
    },
    /// The router names a model and its port with every request in b9524.
    Named {
        model: &'a str,
        port: u16,
    },
    LoadingFile(&'a str),
    ExitCommand,
    Launched {
        slot: i64,
        task: i64,
        copy: bool,
    },
    PromptTime {
        task: i64,
        tokens: u64,
        ms: f64,
    },
    OutputTime {
        task: i64,
        tokens: u64,
        ms: f64,
    },
    Draft {
        task: i64,
        accepted: u64,
        drafted: u64,
    },
    Reading {
        task: i64,
        tokens: u64,
        progress: f64,
    },
    Written {
        task: i64,
        tokens: u64,
    },
    Released {
        slot: i64,
        task: i64,
        held: u64,
        full: bool,
    },
    Failed {
        task: i64,
        why: &'a str,
    },
    NotLaunched {
        task: i64,
    },
    Cancel {
        task: i64,
    },
    /// Clearly about a request, in words this reader does not know.
    Unknown,
    Other,
}

pub fn split(line: &str) -> Line<'_> {
    let (port, rest) = match line.strip_prefix('[').and_then(|l| l.split_once("] ")) {
        Some((port, rest)) if port.len() <= 5 => match port.trim_start().parse().ok() {
            Some(port) => (Some(port), rest),
            None => (None, line),
        },
        _ => (None, line),
    };
    let clocked = rest.split_once(' ').and_then(|(clock, after)| {
        let clock = seconds(clock)?;
        let (level, text) = after.split_at_checked(2)?;
        matches!(level, "I " | "W " | "E " | "D " | "T ").then_some((clock, text))
    });
    match clocked {
        Some((clock, text)) => Line {
            port,
            clock: Some(clock),
            text,
        },
        None => Line {
            port,
            clock: None,
            text: rest,
        },
    }
}

/// `M.SS.mmm.uuu`, minutes without an upper limit.
fn seconds(clock: &str) -> Option<f64> {
    let mut parts = clock.split('.');
    let mut next = |digits: Option<usize>| {
        let part = parts.next()?;
        let right =
            digits.is_none_or(|n| part.len() == n) && part.bytes().all(|b| b.is_ascii_digit());
        right.then(|| part.parse::<u32>().ok())?.map(f64::from)
    };
    let (m, s, ms, us) = (next(None)?, next(Some(2))?, next(Some(3))?, next(Some(3))?);
    parts
        .next()
        .is_none()
        .then_some(m * 60.0 + s + ms / 1e3 + us / 1e6)
}

/// The number that follows `mark`.
fn after<T: std::str::FromStr>(text: &str, mark: &str) -> Option<T> {
    let rest = &text[text.find(mark)? + mark.len()..];
    let rest = rest.trim_start();
    let end = rest
        .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-')))
        .unwrap_or(rest.len());
    rest[..end].parse().ok()
}

pub fn read<'a>(line: &Line<'a>) -> Said<'a> {
    let text = line.text;
    if let Some(rest) = text.strip_prefix("===== dashboard start ") {
        return rest.strip_suffix(" =====").map_or(Said::Other, Said::Start);
    }
    if text.starts_with("slot ") {
        return slot(text).unwrap_or(Said::Other);
    }
    let Some((_, said)) = text.strip_prefix("srv ").and_then(|t| t.split_once(": ")) else {
        return if text.contains("tokens per second") {
            Said::Unknown
        } else {
            Said::Other
        };
    };
    let said = said.trim_start();
    server(said).unwrap_or(Said::Other)
}

/// `slot <function>: id <slot> | task <task> | <what>`
fn slot(text: &str) -> Option<Said<'_>> {
    let Some((slot, rest)) = text
        .split_once(": id ")
        .and_then(|(_, t)| t.split_once(" | task "))
    else {
        return text.contains("task").then_some(Said::Unknown);
    };
    let (task, what) = rest.split_once(" | ")?;
    let (slot, task): (i64, i64) = (slot.trim().parse().ok()?, task.trim().parse().ok()?);
    if task < 0 {
        return None;
    }
    let what = what.trim_start();
    let time = |mark| Some((after(what, mark)?, after(what, " ms / ")?));
    if what.starts_with("processing task") {
        let copy = after(what, "is_child = ") == Some(1);
        return Some(Said::Launched { slot, task, copy });
    }
    if what.starts_with("stop processing") {
        let held = after(what, "n_tokens = ")?;
        let full = after(what, "truncated = ") == Some(1);
        return Some(Said::Released {
            slot,
            task,
            held,
            full,
        });
    }
    if what.starts_with("prompt eval time =") {
        let (ms, tokens) = time("prompt eval time =")?;
        return Some(Said::PromptTime { task, tokens, ms });
    }
    if what.starts_with("eval time =") {
        let (ms, tokens) = time("eval time =")?;
        return Some(Said::OutputTime { task, tokens, ms });
    }
    if what.starts_with("draft acceptance") {
        let accepted = after(what, "(")?;
        let drafted = after(what, "accepted / ")?;
        return Some(Said::Draft {
            task,
            accepted,
            drafted,
        });
    }
    if what.starts_with("prompt processing, n_tokens =") {
        let progress: f64 = after(what, "progress = ")?;
        let tokens = after(what, "n_tokens = ")?;
        return Some(Said::Reading {
            task,
            tokens,
            progress: progress.clamp(0.0, 1.0),
        });
    }
    if what.starts_with("n_decoded =") || what.starts_with("n_gen =") {
        return Some(Said::Written {
            task,
            tokens: after(what, "=")?,
        });
    }
    Some(if what.contains("tokens per second") {
        Said::Unknown
    } else {
        Said::Other
    })
}

fn server(said: &str) -> Option<Said<'_>> {
    if let Some(rest) = said.strip_prefix("task id = ") {
        let (task, why) = rest.split_once(", error: ")?;
        return Some(Said::Failed {
            task: task.parse().ok()?,
            why: why.trim(),
        });
    }
    if let Some(task) = said.strip_prefix("cancel task, id_task = ") {
        return Some(Said::Cancel {
            task: task.trim().parse().ok()?,
        });
    }
    if said.starts_with("failed to launch slot with") {
        return Some(Said::NotLaunched {
            task: after(said, "id_task = ")?,
        });
    }
    let named = |rest: &'static str| said.strip_prefix(rest)?.rsplit_once(" on port ");
    if let Some((model, port)) = named("spawning server instance with name=") {
        return Some(Said::Spawn {
            model,
            port: port.trim().parse().ok()?,
        });
    }
    if let Some((model, port)) = named("proxying request to model ") {
        return Some(Said::Named {
            model,
            port: port.trim().parse().ok()?,
        });
    }
    if let Some((model, status)) = said
        .strip_prefix("instance name=")
        .and_then(|t| t.rsplit_once(" exited with status "))
    {
        return Some(Said::Exited {
            model,
            status: status.trim().parse().ok()?,
        });
    }
    if let Some(path) = said.strip_prefix("loading model '") {
        return Some(Said::LoadingFile(path.strip_suffix('\'')?));
    }
    said.starts_with("exit command received")
        .then_some(Said::ExitCommand)
}

/// `/a/b/name.gguf` or `C:\a\name.gguf` to `name`.
pub fn stem(path: &str) -> &str {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    name.strip_suffix(".gguf").unwrap_or(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_taken_apart() {
        let line = split("[  123] 65.04.003.002 I srv  x: y");
        assert_eq!((line.port, line.text), (Some(123), "srv  x: y"));
        assert!((line.clock.unwrap() - 3904.003002).abs() < 1e-9);
        let plain = split("[INFO] 1.2 text");
        assert_eq!(
            (plain.port, plain.clock, plain.text),
            (None, None, "[INFO] 1.2 text")
        );
        assert_eq!(split("0.00.017.115 ü").clock, None);
    }

    #[test]
    fn names_may_hold_anything() {
        let read = |t| {
            read(&Line {
                port: None,
                clock: None,
                text: t,
            })
        };
        let spawn =
            read("srv          load: spawning server instance with name=a on port b on port 80");
        assert_eq!(
            spawn,
            Said::Spawn {
                model: "a on port b",
                port: 80
            }
        );
        let gone = read("srv           run: instance name=x: y exited with status -1073741819");
        assert_eq!(
            gone,
            Said::Exited {
                model: "x: y",
                status: -1073741819
            }
        );
        assert_eq!(stem(r"C:\m\Qwen 3.gguf"), "Qwen 3");
    }

    #[test]
    fn draft_lines_of_both_builds() {
        let read = |t| {
            read(&Line {
                port: None,
                clock: None,
                text: t,
            })
        };
        let want = Said::Draft {
            task: 4,
            accepted: 12,
            drafted: 20,
        };
        assert_eq!(
            read(
                "slot print_timing: id  0 | task 4 | draft acceptance = 0.60000 (   12 accepted /    20 generated)"
            ),
            want
        );
        assert_eq!(
            read(
                "slot print_timing: id  0 | task 4 | draft acceptance = 0.60000 (   12 accepted /    20 generated), mean len =  2.40"
            ),
            want
        );
    }
}
