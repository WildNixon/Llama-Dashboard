# Setup

From `llama-dash.exe` to a running page. You need Windows and a `llama-server.exe` from llama.cpp. You do not need Python or Rust.

## 1. Get the program

There is no released version yet. Until there is, GitHub builds the program each time the code changes:

1. Open the project on GitHub and go to **Actions**.
2. Open the newest **CI** run that is green.
3. Under **Artifacts**, download `llama-dash`. It is a zip with the program, `start_llama_dash.bat`, these guides and the project files.

Unpack it into the dashboard's folder. For someone coming from the old dashboard, that is the folder with `config.json`. The zip holds no settings and no history, so it overwrites neither. A project file of the same name in `projects\` is overwritten.

## 2. Check config.json

`config.json` holds the settings of the dashboard itself. If the file is missing, the program writes one with the defaults at its first start. The lines to check:

| Key | Default | What it is |
|---|---|---|
| `server_exe` | `D:\Shiro\llm\llamacpp-cuda\llama-server.exe` | your `llama-server.exe` |
| `models_dir` | `D:\Shiro\llm\models` | the folder with your `.gguf` files |
| `dashboard_port` | 8780 | the port of the page |
| `router_port` | 8080 | the port of llama-server |
| `models_max` | 2 | how many models may be loaded at once |
| `default_ctx` | 8192 | the context written into a new `models.ini` |

Write each `\` twice, as in `"D:\\models"`. That is how a JSON file spells it.

The file is read once, at the start. After a change, close the dashboard and start it again. A value that cannot be used is replaced by its default, and the page and the log name it.

More keys, all optional, are in the [contract](../API.md#running-it). Two are useful early:

- `watch_groups`: names for other model servers on this PC, so a project can refuse to start while they are up. See [Projects](projects.md#blocked_by).
- `engines`: a second llama.cpp build beside the first, for a project that needs it.

## 3. Start it

Double-click `start_llama_dash.bat`. It opens a window, and then the page in your browser at `http://127.0.0.1:8780/`.

Leave the window open. Closing it ends the dashboard, not the models: a running llama-server goes on, and the dashboard finds it again at the next start.

The dashboard never starts llama-server by itself. The top of the page says **Server stopped** until you press **Start server**, or press **Set up** on a profile under **Projects**.

You can also start it from a terminal, in the dashboard's folder:

```
llama-dash.exe --open
llama-dash.exe --version
llama-dash.exe --help
llama-dash.exe --dir D:\another\folder --open
```

`--dir` names the folder with the files. Without it, that is the folder of the program.

If the dashboard is already running, starting it again only opens the page.

## Where things are

All in the dashboard's folder:

| File or folder | What it holds |
|---|---|
| `config.json` | the settings of the dashboard |
| `models.ini` | your models, with context and slots for each. Made from `models_dir` if it is missing. **Rescan folder** under **Models** adds new files |
| `projects\` | one `.toml` file for each project. See [Projects](projects.md) |
| `profiles.json` | the profiles of the old dashboard. Still read |
| `dash.db` and two helper files beside it | the history: calls, measurements and runs. Rows older than 90 days are deleted; `keep_days` changes that |
| `logs\launcher.log` | what the dashboard did |
| `logs\llama-server.log` | what llama-server wrote. When it has grown past 50 MB, the next server start keeps it as `llama-server.log.old` and begins a new one; `log_max_mb` changes that |
| `logs\runs\` | a report of each run, as a page you can open |

## What comes along from the old dashboard

Put `llama-dash.exe` in the old dashboard's folder and it uses what is there.

| Old | New |
|---|---|
| `config.json` | Read as it is. All old keys keep their meaning |
| `models.ini` | Read as it is, with your context and slots |
| `profiles.json` | Read as it is. Its profiles are shown under a project named `default` |
| Call history (`logs\calls.jsonl`) | Copied into `dash.db` at each start, each call once. The file is left alone. For these calls the page does not know how much of the prompt was reused |
| A running llama-server that the old dashboard started | Found and used. It is not restarted |

Not carried over: the charts of the old Performance page. The old dashboard kept them in memory only.

### Turning profiles.json into a project file

This is optional. A project file can do more than `profiles.json`: the queue, restarts after a crash, a minimum speed. To copy your profiles into one, run this in the dashboard's folder:

```
llama-dash.exe import
```

It writes `projects\imported.toml` and says how many profiles it wrote. `profiles.json` is not changed. If `imported.toml` is already there, nothing is written; rename or delete that file to import again. The button **Import profiles.json** under **Projects** does the same.

A profile in a project file is used before one with the same name in `profiles.json`.

## Only one at a time

The old and the new dashboard use the same port, 8780. Only one program can have it.

If one of them is running, starting the new one says `The dashboard is already running at http://127.0.0.1:8780/` and opens the page of the one that runs. So if you see the old page, close the old dashboard first.

Do not give them two different ports to run both. They would work on the same files and the same llama-server.

## Going back to the old dashboard

1. Close the window of the new one, or press Ctrl+C in it.
2. Double-click `start_dashboard.bat`.

You lose nothing by going back. The new program keeps `config.json`, `models.ini` and `profiles.json` in the form the old one reads. Changes you made to a model's context or slots are in those files, so the old one has them too.

The old one does not read `projects\` or `dash.db`. So it does not show your project files, or calls made while the new one ran. Both are still there when you start the new one again. Calls made while the old one ran are then copied over from `logs\calls.jsonl`.
