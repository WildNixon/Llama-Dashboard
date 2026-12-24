# Llama Dashboard

A page on your own PC that starts, watches and shares one llama.cpp server. It is for a Windows PC with one graphics card that several projects use in turn.

- See what each model does now: reading a prompt, writing, waiting or not answering.
- Start a set of models for a project with one press, and get a clear reason when it is not ready.
- Let projects ask for the card. They wait in line, and nothing starts without your Allow unless you say so in the project's file.
- Look back at every call and every run.

It is one program, `llama-dash.exe`. It needs no Python and no Rust. The page is only open to this PC (`127.0.0.1`).

## First start

1. Get the zip with `llama-dash.exe` and unpack it into this folder. [Setup](docs/guide/setup.md) says where to get it.
2. Close the old dashboard if it is running. Both use port 8780.
3. Open `config.json` and check `server_exe` (your `llama-server.exe`) and `models_dir` (your folder of `.gguf` files).
4. Double-click `start_llama_dash.bat`. The page opens at `http://127.0.0.1:8780/`.
5. Press **Start server**. Then open **Models** and press **Load**, or open **Projects** and press **Set up** on a profile.

Closing the window ends the dashboard. The models go on running, and the dashboard finds them again at its next start.

## Guides

- [Setup](docs/guide/setup.md): from the program to a running page, what is kept from the old dashboard, and how to go back.
- [First run on your PC](docs/guide/first-run.md): what to try before this is called 1.0.
- [Projects](docs/guide/projects.md): add a project, share the card between two, the queue, Stop and Allow.
- [Using the card from a program](docs/guide/api.md): complete examples in Python and PowerShell.
- [Troubleshooting](docs/guide/troubleshooting.md): from what you see to what to do.

For programmers: [the API contract](docs/API.md) and [how it is built](docs/ARCHITECTURE.md).

## The old dashboard

The first version is `launcher.py`, a Python program. It stays here until the new one has replaced it.

- Start it with `start_dashboard.bat`. It needs Python.
- It uses the same `config.json`, `models.ini` and `profiles.json`, and the same port. So run one of the two at a time.
- `index.html` is its page. The new program shows that page too, at `http://127.0.0.1:8780/classic`.
- `test_dashboard.py` tests it against a real `llama-server`.
