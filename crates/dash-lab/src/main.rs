use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use candle_core::Device;
use clap::{Args, Parser, Subcommand};

use dash_lab::check::{Comparison, Reference, compare};
use dash_lab::config::ModelConfig;
use dash_lab::engine::{self, Engine};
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
    /// Ask llama.cpp for its top predictions
    Reference {
        /// Address of a running llama-server, for example http://127.0.0.1:8080
        #[arg(long, conflicts_with = "engine", required_unless_present = "engine")]
        server: Option<String>,
        /// The llama-server program: started for this question only, on the
        /// processor, with the settings that compressed models need
        #[arg(long, requires = "model")]
        engine: Option<PathBuf>,
        /// With --engine the GGUF file; with --server the model id, when it holds several
        #[arg(long)]
        model: Option<String>,
        /// The prompt as token numbers: 1,2,3
        #[arg(
            long,
            value_delimiter = ',',
            required_unless_present = "prompt",
            conflicts_with = "prompt"
        )]
        tokens: Vec<u32>,
        /// The prompt as text; llama-server splits it into tokens
        #[arg(long)]
        prompt: Option<String>,
        /// Context size for --engine; by default just enough for the prompt
        #[arg(long, requires = "engine")]
        ctx: Option<usize>,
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
    #[arg(long, requires = "splitter")]
    prompt: Option<String>,
    /// llama.cpp's predictions: {"top": [[token, logprob], ...]}. Without it, --engine or --server is asked
    #[arg(long, required_unless_present_any = ["engine", "server"])]
    reference: Option<PathBuf>,
    /// The llama-server program: started for this question only, on the
    /// processor, with the settings that compressed models need
    #[arg(long, group = "splitter", conflicts_with = "reference")]
    engine: Option<PathBuf>,
    /// Address of a llama-server that has the same model
    #[arg(long, group = "splitter")]
    server: Option<String>,
    /// Model id on that server, when it holds several
    #[arg(long, requires = "server")]
    server_model: Option<String>,
    /// Context size per slot llama.cpp ran with, or runs with for --engine; matters for Phi-3 long-context models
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
            engine,
            model,
            tokens,
            prompt,
            ctx,
            out,
        } => source(server, engine, model, &tokens, prompt.as_deref(), ctx)
            .and_then(|source| reference(source, tokens, prompt, out)),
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

fn run(input: &Input, out: &Path) -> Result<()> {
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

/// Where llama.cpp's answers come from.
enum Source {
    Server(Server),
    Engine(Engine),
}

impl Source {
    fn tokenize(&self, prompt: &str) -> Result<Vec<u32>> {
        match self {
            Self::Server(server) => server.tokenize(prompt),
            Self::Engine(engine) => engine.tokenize(prompt),
        }
    }

    fn reference(&self, tokens: &[u32]) -> Result<Reference> {
        match self {
            Self::Server(server) => server.reference(tokens),
            Self::Engine(engine) => engine.reference(tokens),
        }
    }
}

fn source(
    server: Option<String>,
    engine: Option<PathBuf>,
    model: Option<String>,
    tokens: &[u32],
    prompt: Option<&str>,
    ctx: Option<usize>,
) -> Result<Source> {
    match (engine, server, model) {
        (Some(program), _, Some(model)) => {
            start(&program, model.as_ref(), tokens, prompt, ctx).map(Source::Engine)
        }
        (None, Some(url), model) => Server::new(&url, model).map(Source::Server),
        _ => bail!("Give --server URL, or --engine EXE with --model FILE."),
    }
}

fn start(
    program: &Path,
    model: &Path,
    tokens: &[u32],
    prompt: Option<&str>,
    ctx: Option<usize>,
) -> Result<Engine> {
    // Standard output may be the reference itself.
    eprintln!("Starting llama-server for one question, on the processor...");
    let context = ctx.unwrap_or_else(|| engine::context_for(tokens, prompt));
    Engine::start(program, model, context)
}

fn reference(
    source: Source,
    tokens: Vec<u32>,
    prompt: Option<String>,
    out: Option<PathBuf>,
) -> Result<()> {
    let tokens = match prompt {
        Some(prompt) => source.tokenize(&prompt)?,
        None => tokens,
    };
    let answer = source.reference(&tokens)?;
    drop(source);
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
    // Before anyone is asked: a refusal should not wait for a model to load.
    let limits = ModelConfig::read(&file, None)?;
    let ensure_possible = |tokens: &[u32]| {
        ensure_tokens(&limits, tokens)?;
        if draw {
            report::ensure_drawable(&limits, tokens.len())?;
        }
        Ok::<_, anyhow::Error>(())
    };
    if input.prompt.is_none() {
        ensure_possible(&input.tokens)?;
    }

    let source = match (&input.engine, &input.server) {
        (Some(program), _) => {
            let prompt = input.prompt.as_deref();
            let engine = start(program, &input.model, &input.tokens, prompt, input.ctx)?;
            Some(Source::Engine(engine))
        }
        (None, Some(url)) => Some(Source::Server(Server::new(
            url,
            input.server_model.clone(),
        )?)),
        (None, None) => None,
    };
    let tokens = match (&input.prompt, &source) {
        (Some(prompt), Some(source)) => source.tokenize(prompt)?,
        _ => input.tokens.clone(),
    };
    ensure_possible(&tokens)?;
    let reference = match (&input.reference, &source) {
        (Some(path), _) => Reference::read(path)?,
        (None, Some(source)) => source.reference(&tokens)?,
        (None, None) => bail!(
            "Give --reference FILE, --engine EXE or --server URL: without llama.cpp's predictions nothing can be checked."
        ),
    };
    // Stops our own llama-server: its memory is needed for the model here.
    drop(source);

    let config = ModelConfig::read(&file, input.ctx.or(reference.n_ctx))?;
    reference.validate(&tokens, config.vocab)?;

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
            "Refused: the predictions differ from llama.cpp's, so nothing is drawn. {}. {}",
            comparison.problems.join("; "),
            advice(input, model.is_compressed())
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

fn ensure_tokens(config: &ModelConfig, tokens: &[u32]) -> Result<()> {
    if tokens.is_empty() {
        bail!("The prompt is empty. Give at least one token.");
    }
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
    Ok(())
}

/// What to try after a check that failed.
fn advice(input: &Input, compressed: bool) -> &'static str {
    if input.engine.is_some() {
        if compressed && input.cuda {
            return "The reference was made on the processor, which rounds compressed models differently from a graphics card: leave out --cuda.";
        }
        if compressed {
            return "The reference was already made with the settings that compare best. llama.cpp's own answers for a compressed model still move with its rounding, and more so for longer prompts: try fewer tokens. If a prompt of a few tokens differs too, dash-lab cannot be trusted with this model.";
        }
        return "The reference was made with the settings that compare best, so dash-lab cannot be trusted with this model.";
    }
    if compressed {
        return "This model is compressed, and llama.cpp's own answers for such a model move with its settings. Use --engine EXE, with EXE the llama-server program, in place of --server or --reference: it starts a llama-server of its own with the settings that compare best.";
    }
    "Check that the reference is for this file and these tokens. If it is, dash-lab cannot be trusted with this model."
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
