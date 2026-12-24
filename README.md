# Llama Dashboard

**Start llama.cpp, load models, and see what each one is doing, from one page on your own Windows PC.**

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/dashboard-dark.png">
  <img alt="The Overview page: the server is running, one model is writing, and the page shows its speed, its context and the graphics memory." src="docs/images/dashboard-light.png">
</picture>

*The real page with stand-in models. The names and figures are examples, not a speed claim.*

Llama Dashboard runs one [llama.cpp](https://github.com/ggml-org/llama.cpp) server and shares it between everything on your PC that needs a local model. It is made for a PC with one NVIDIA graphics card.

- **Load and unload models** with a button, and set context size and slots for each one.
- **See what is happening now:** reading a prompt, writing, waiting or not answering, with live speed and graphics memory.
- **Know if it fits** before you load it, from an estimate of the graphics memory.
- **Set up a whole project** with one press. A project is a small text file that names its models and settings.
- **Share the card.** Programs ask for it over a local API and wait in line. Nothing takes it without your Allow, unless you permit that in the project's file.
- **Look back** at every call and run, compare runs, and test which settings are faster.

It is one program written in Rust. You need neither Rust nor Python to use it. The page answers only on your own PC (`127.0.0.1`), and models go on running when you close the dashboard.

> **Status: 0.9, before 1.0.** The automatic tests pass on Windows and Linux. The [last checks on a real PC](docs/guide/first-run.md) are still being done.

## Install

You need Windows 10 or 11, a `llama-server.exe` from [llama.cpp's releases](https://github.com/ggml-org/llama.cpp/releases), and one or more models as `.gguf` files.

1. Download the `llama-dash` zip from [Releases](https://github.com/WildNixon/Llama-Dashboard/releases) and unpack all of it into a new folder.
2. Double-click `llama-dash-setup.exe`. It needs no administrator. Windows may warn about an unknown program, because it is not signed: **More info**, then **Run anyway**.
3. Start **Llama Dashboard** from the desktop, then close it again. This writes `config.json` into the folder you installed to.
4. In `config.json`, set `server_exe` to your `llama-server.exe` and `models_dir` to your folder of models. Write each `\` twice, as in `"D:\\models"`.
5. Start **Llama Dashboard** again and press **Start server**. Then open **Models** and press **Load**.

The page has a window of its own. The dashboard itself is the small console window on the taskbar; closing that one ends it.

To update, download the new zip into your Downloads folder and start **Update Llama Dashboard** from the Start menu. Updates keep your settings, history and changed project files. [Setup](docs/guide/setup.md) has the details, and how to go back or uninstall.

## Use it from your own program

Send requests to llama.cpp as usual, on port 8080. To take turns with other programs, ask the dashboard for the card first. [Using the card from a program](docs/guide/api.md) has complete examples in Python and PowerShell.

## Guides

| | |
|---|---|
| [Setup](docs/guide/setup.md) | install, settings, update, go back, uninstall |
| [Projects](docs/guide/projects.md) | add a project, share the card, the queue, Stop and Allow |
| [Using the card from a program](docs/guide/api.md) | examples in Python and PowerShell |
| [Troubleshooting](docs/guide/troubleshooting.md) | from what you see to what to do |
| [API](docs/API.md) | every request and answer |
| [How it is built](docs/ARCHITECTURE.md) | the parts and how they work together |
| [Roadmap](docs/ROADMAP.md) | what is done and what is left before 1.0 |

## Build it yourself

You need [Rust](https://rustup.rs) with the `wasm32-unknown-unknown` target. The page is built first, because it goes into the program:

```
rustup target add wasm32-unknown-unknown
bash crates/dash-ui/build.sh          # on Windows: crates\dash-ui\build.ps1
cargo build --release --workspace
cargo test --workspace
```

The tests need no graphics card and no model: a stand-in plays llama.cpp's part.

## The old version

`launcher.py`, `index.html`, `test_dashboard.py` and `start_dashboard.bat` are the first version, in Python. They stay until 1.0. Both use port 8780, so run one at a time.

## License

[MIT](LICENSE)
