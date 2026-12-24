use dash_core::{App, Options, config::Config, projects::Registry, util};
use std::{path::PathBuf, process::ExitCode, time::Duration};

const HELP: &str = "llama-dash [--dir DIR] [--open | --app]
llama-dash --version
llama-dash import [--dir DIR]

  --dir DIR   the folder with config.json, models.ini and logs (default: the folder of this program)
  --open      open the dashboard in the browser
  --app       open it in a window of its own, as the shortcut does
  import      copy the profiles in profiles.json to projects/imported.toml";

struct Args {
    dir: PathBuf,
    open: bool,
    app: bool,
    import: bool,
}

/// None when there is nothing left to do, with the exit code.
fn args() -> Result<Args, ExitCode> {
    let own = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(PathBuf::from));
    let mut out = Args {
        dir: own.unwrap_or_else(|| ".".into()),
        open: false,
        app: false,
        import: false,
    };
    let mut left = std::env::args_os().skip(1);
    while let Some(a) = left.next() {
        match a.to_str() {
            Some("--version" | "-V") => {
                // Setup reads the second number, before it goes back to an older version.
                let form = dash_data::store::FORM;
                println!("llama-dash {} (history {form})", env!("CARGO_PKG_VERSION"));
                return Err(ExitCode::SUCCESS);
            }
            Some("--help" | "-h") => {
                println!("{HELP}");
                return Err(ExitCode::SUCCESS);
            }
            Some("--open") => out.open = true,
            Some("--app") => out.app = true,
            Some("import") => out.import = true,
            Some("--dir") => match left.next() {
                Some(d) => out.dir = d.into(),
                None => return Err(wrong("--dir needs a folder")),
            },
            Some(s) if s.starts_with("--dir=") => out.dir = s["--dir=".len()..].into(),
            _ => return Err(wrong(&format!("unknown argument {}", a.to_string_lossy()))),
        }
    }
    out.dir = std::path::absolute(&out.dir).unwrap_or(out.dir);
    Ok(out)
}

fn wrong(why: &str) -> ExitCode {
    eprintln!("{why}\n\n{HELP}");
    ExitCode::from(2)
}

fn main() -> ExitCode {
    util::remember_time_zone();
    let args = match args() {
        Ok(a) => a,
        Err(code) => return code,
    };
    if args.import {
        return match Registry::new(&args.dir).import() {
            Ok((file, n)) => {
                println!(
                    "Wrote {n} profiles to {}. profiles.json is unchanged.",
                    file.display()
                );
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("{e}");
                ExitCode::FAILURE
            }
        };
    }
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(r) => r,
        Err(e) => {
            eprintln!("The program could not start its threads: {e}");
            return ExitCode::FAILURE;
        }
    };
    let app = args.app;
    match runtime.block_on(run(args)) {
        Ok(code) => code,
        Err(e) => {
            let why = format!("The dashboard could not start: {e:#}");
            eprintln!("{why}");
            if app {
                dash_platform::native().show_error(&why);
            }
            ExitCode::FAILURE
        }
    }
}

async fn run(args: Args) -> anyhow::Result<ExitCode> {
    if !args.dir.is_dir() {
        anyhow::bail!(
            "the folder {} does not exist. Give another one with --dir.",
            args.dir.display()
        );
    }
    let (cfg, problems) = Config::load(&args.dir.join("config.json"));
    let port = cfg.dashboard_port;
    let url = format!("http://127.0.0.1:{port}/");
    let sys = dash_platform::native();
    let show = || match (args.app, args.open) {
        (true, _) => sys.open_app(&url),
        (_, true) => sys.open_browser(&url),
        _ => {}
    };
    let refuse = |why: String| {
        println!("{why}");
        if args.app {
            sys.show_error(&why);
        }
        Ok(ExitCode::from(2))
    };
    // The port comes first: it is what keeps two dashboards from using one folder.
    let listener = match tokio::net::TcpListener::bind(("127.0.0.1", port)).await {
        Ok(l) => l,
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
            if is_dashboard(&url).await {
                println!("The dashboard is already running at {url}");
                show();
                return Ok(ExitCode::SUCCESS);
            }
            return refuse(format!(
                "Port {port} is in use by another program. Change dashboard_port in config.json."
            ));
        }
        Err(e) => {
            return refuse(format!(
                "Port {port} cannot be used ({e}). Change dashboard_port in config.json."
            ));
        }
    };
    let app = App::boot(Options::new(&args.dir), cfg, problems, sys.clone()).await?;
    app.log(&format!(
        "dashboard {} at {url} (data dir {})",
        env!("CARGO_PKG_VERSION"),
        args.dir.display()
    ));
    show();
    tokio::select! {
        r = dash_server::serve(app.clone(), listener) => r?,
        // Models go on running without us; that is the point of the detached start.
        _ = tokio::signal::ctrl_c() => {}
    }
    Ok(ExitCode::SUCCESS)
}

async fn is_dashboard(url: &str) -> bool {
    let ask = async {
        // A first dashboard may still be reading its log.
        let http = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(5))
            .build()
            .ok()?;
        let v: serde_json::Value = http
            .get(format!("{url}api/ping"))
            .send()
            .await
            .ok()?
            .json()
            .await
            .ok()?;
        Some(v.get("app")?.as_str()? == "llama-dashboard")
    };
    ask.await == Some(true)
}
