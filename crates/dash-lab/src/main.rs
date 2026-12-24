use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use candle_core::Device;
use clap::{Args, Parser, Subcommand};

use dash_lab::check::{Comparison, Reference, compare};
use dash_lab::config::ModelConfig;
use dash_lab::gguf::GgufFile;
use dash_lab::memory::{self, amount};
use dash_lab::model::{Arithmetic, Model, Trace};
use dash_lab::report::{self, Report};
use dash_lab::server::Server;
use dash_lab::vocab::Vocab;

/// Shows attention, attention entropy and the logit lens of a GGUF model for
/// one prompt, after checking its predictions against llama.cpp's.
#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Compare this program's predictions with llama.cpp's, and draw nothing
    Check(Input),
    /// Check, then write lab.json and lab.html
    Run {
        #[command(flatten)]
        input: Input,
        /// Folder for lab.json and lab.html
        #[arg(long)]
        out: PathBuf,
    },
    /// Ask a running llama-server for its top predictions
    Reference {
        /// Address of llama-server, for example http://127.0.0.1:8080
        #[arg(long)]
        server: String,
        /// Model id, for a server that holds several
        #[arg(long)]
        model: Option<String>,
        /// The prompt as token numbers: 1,2,3
        #[arg(long, value_delimiter = ',', required = true)]
        tokens: Vec<u32>,
        /// File to write; without it the reference is printed
        #[arg(long)]
        out: Option<PathBuf>,
    },
}

#[derive(Args)]
struct Input {
    /// The GGUF file
    #[arg(long)]
    model: PathBuf,
    /// The prompt as token numbers: 1,2,3
    #[arg(
        long,
        value_delimiter = ',',
        required_unless_present = "prompt",
        conflicts_with = "prompt"
    )]
    tokens: Vec<u32>,
    /// The prompt as text; llama-server splits it into tokens
    #[arg(long, requires = "server")]
    prompt: Option<String>,
    /// llama.cpp's predictions: {"top": [[token, logprob], ...]}. Without it, --server is asked
    #[arg(long, required_unless_present = "server")]
    reference: Option<PathBuf>,
    /// Address of a llama-server that has the same model
    #[arg(long)]
    server: Option<String>,
    /// Model id on that server, when it holds several
    #[arg(long, requires = "server")]
    server_model: Option<String>,
    /// Context size per slot llama.cpp ran with; matters for Phi-3 long-context models
    #[arg(long)]
    ctx: Option<usize>,
    /// Use the graphics card (only in a build with the cuda feature)
    #[arg(long)]
    cuda: bool,
}

fn main() -> ExitCode {
    let result = match Cli::parse().command {
        Command::Check(input) => check(&input),
        Command::Run { input, out } => run(&input, &out),
        Command::Reference {
            server,
            model,
            tokens,
            out,
        } => reference(&server, model, &tokens, out),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("dash-lab: {e}");
            for cause in e.chain().skip(1) {
                eprintln!("  Cause: {cause}");
            }
            ExitCode::FAILURE
        }
    }
}

fn check(input: &Input) -> Result<()> {
    checked(input, false).map(|_| ())
}

fn run(input: &Input, out: &std::path::Path) -> Result<()> {
    let checked = match checked(input, true) {
        Ok(checked) => checked,
        Err(e) if out.join("lab.html").exists() => {
            return Err(e.context(format!(
                "Nothing was drawn. The lab.html already in {} is from an earlier run.",
                out.display()
            )));
        }
        Err(e) => return Err(e),
    };
    println!("Reading every layer's predictions (logit lens)...");
    let report = Report {
        config: &checked.model.config,
        file_name: input
            .model
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        tokens: &checked.tokens,
        vocab: &checked.vocab,
        lens: report::lens(&checked.model, &checked.trace)?,
        trace: &checked.trace,
        comparison: &checked.comparison,
        reference: &checked.reference,
    };
    let (json, html) = report.write(out)?;
    println!("Wrote {} and {}", json.display(), html.display());
    Ok(())
}

fn reference(url: &str, model: Option<String>, tokens: &[u32], out: Option<PathBuf>) -> Result<()> {
    let answer = Server::new(url, model)?.reference(tokens)?;
    let text = serde_json::to_string(&answer)?;
    match out {
        None => println!("{text}"),
        Some(path) => {
            std::fs::write(&path, text + "\n").with_context(|| {
                format!(
                    "Cannot write {}. Check the folder given with --out.",
                    path.display()
                )
            })?;
            println!("Wrote {}", path.display());
        }
    }
    Ok(())
}

struct Checked {
    model: Model,
    tokens: Vec<u32>,
    vocab: Vocab,
    trace: Trace,
    reference: Reference,
    comparison: Comparison,
}

/// Runs the prompt and returns only when llama.cpp's predictions are matched.
fn checked(input: &Input, draw: bool) -> Result<Checked> {
    let file = GgufFile::open(&input.model)?;
    // Before the server is asked: a refusal should not wait for a model to load.
    ModelConfig::read(&file, None)?;

    let server = match &input.server {
        Some(url) => Some(Server::new(url, input.server_model.clone())?),
        None => None,
    };
    let tokens = match (&input.prompt, &server) {
        (Some(prompt), Some(server)) => server.tokenize(prompt)?,
        _ => input.tokens.clone(),
    };
    if tokens.is_empty() {
        bail!("The prompt is empty. Give at least one token.");
    }
    let reference = match (&input.reference, &server) {
        (Some(path), _) => Reference::read(path)?,
        (None, Some(server)) => server.reference(&tokens)?,
        (None, None) => bail!(
            "Give --reference FILE or --server URL: without llama.cpp's predictions nothing can be checked."
        ),
    };

    let config = ModelConfig::read(&file, input.ctx.or(reference.n_ctx))?;
    if let Some(token) = tokens.iter().find(|t| **t as usize >= config.vocab) {
        bail!(
            "Token {token} does not exist: this model has {} tokens, counted from 0.",
            config.vocab
        );
    }
    if tokens.len() > config.context {
        bail!(
            "The prompt has {} tokens but the model reads at most {}. Use a shorter prompt.",
            tokens.len(),
            config.context
        );
    }
    reference.validate(&tokens, config.vocab)?;
    if draw {
        report::ensure_drawable(&config, tokens.len())?;
    }

    let device = device(input.cuda)?;
    println!(
        "{}: {}, {} layers, {} heads of {}, {} tokens in the prompt",
        input.model.display(),
        config.arch_name,
        config.layers,
        config.heads,
        config.head_dim,
        tokens.len()
    );
    let needs = memory::needs(&file, &config, tokens.len(), draw, !device.is_cpu());
    ensure_memory(&needs, &device)?;

    let vocab = Vocab::read(&file);
    let mut model = Model::load(file, config, device)?;
    let (trace, comparison) = closest(&mut model, &tokens, &reference, draw)?;
    print_comparison(&comparison, &vocab);
    if !comparison.passed() {
        bail!(
            "Refused: the predictions differ from llama.cpp's, so nothing is drawn. {}. Check that the reference is for this file and these tokens. llama.cpp's own answers move a little with its settings; the closest comparison is a reference from llama-server started with -ngl 0 -ctk f32 -ctv f32 -fa off. If that differs too, dash-lab cannot be trusted with this model.",
            comparison.problems.join("; ")
        );
    }
    println!(
        "Matches llama.cpp: the largest difference in the top {} is {:.4}, the limit is {} ({}).",
        comparison.rows.len(),
        comparison.max_difference,
        comparison.tolerance,
        report::describe(trace.arithmetic)
    );
    Ok(Checked {
        model,
        tokens,
        vocab,
        trace,
        reference,
        comparison,
    })
}

/// Compressed weights allow two kinds of arithmetic, and which one llama.cpp
/// used depends on where it ran. The second is tried only when the first fails.
fn closest(
    model: &mut Model,
    tokens: &[u32],
    reference: &Reference,
    draw: bool,
) -> Result<(Trace, Comparison)> {
    let full = model.run(tokens, Arithmetic::Full, draw)?;
    let comparison = compare(&full.logits, reference);
    if comparison.passed() || !model.rounding_matters() {
        return Ok((full, comparison));
    }
    drop(full);
    println!(
        "No match at full precision. Trying again with llama.cpp's rounding on a processor..."
    );
    let rounded = model.run(tokens, Arithmetic::Rounded, draw)?;
    let comparison = compare(&rounded.logits, reference);
    Ok((rounded, comparison))
}

fn print_comparison(comparison: &Comparison, vocab: &Vocab) {
    println!(
        "{:>8}  {:>10}  {:>10}  {:>10}  text",
        "token", "llama.cpp", "dash-lab", "difference"
    );
    for row in &comparison.rows {
        println!(
            "{:>8}  {:>10.4}  {:>10.4}  {:>10.4}  {:?}",
            row.token,
            row.llama_cpp,
            row.dash_lab,
            row.difference,
            vocab.text(row.token)
        );
    }
}

fn ensure_memory(needs: &memory::Needs, device: &Device) -> Result<()> {
    let line = format!(
        "Memory needed: about {} ({} for the weights, {} for the work)",
        amount(needs.total()),
        amount(needs.weights),
        amount(needs.work)
    );
    if device.is_cpu() {
        let free = memory::free_on_this_machine();
        println!("{line}; {} is free.", amount(free));
        return memory::ensure_fits(needs, free, "on this machine");
    }
    #[cfg(feature = "cuda")]
    if let Some(free) = memory::free_on_the_card() {
        println!("{line}; {} is free on the graphics card.", amount(free));
        return memory::ensure_fits(needs, free, "on the graphics card");
    }
    println!(
        "{line}; the graphics card's free memory could not be read (nvidia-smi gave no answer)."
    );
    Ok(())
}

#[cfg(feature = "cuda")]
fn device(cuda: bool) -> Result<Device> {
    if !cuda {
        return Ok(Device::Cpu);
    }
    Device::new_cuda(0).context(
        "The graphics card could not be used. Check the NVIDIA driver, or leave out --cuda to run on the processor.",
    )
}

#[cfg(not(feature = "cuda"))]
fn device(cuda: bool) -> Result<Device> {
    if cuda {
        bail!(
            "This build runs on the processor only. Leave out --cuda, or build with: cargo build --release --features cuda"
        );
    }
    Ok(Device::Cpu)
}
