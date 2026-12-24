# Troubleshooting

Find what you see, then do what is beside it. The dashboard writes most reasons on the page. When it does not, look in the [logs](#where-the-logs-are).

## It does not start

| What you see | What to do |
|---|---|
| `llama-dash.exe is missing` | Put `llama-dash.exe` in the same folder as `start_llama_dash.bat`. [Setup](setup.md#1-get-the-program) says where to get it |
| `Port 8780 is in use by another program. Change dashboard_port in config.json.` | Close the other program, or set another `dashboard_port` in `config.json` and start again. The page is then at that port |
| `The dashboard is already running at ...` | Nothing is wrong. Use the page that opened. If it is the old dashboard's page, close the old dashboard and start again |
| The page says `This program was built without its new page` | The program works, but this copy has only the old page, at `/classic`. Get another copy |
| `config.json is not valid JSON` | The defaults are used for now. Correct the file and restart the dashboard. Often a comma is missing, or a `\` is not written twice |

## The page

| What you see | What to do |
|---|---|
| **Launcher offline** | The dashboard is not running. Start `start_llama_dash.bat`; the page reconnects by itself. The models may still be running |
| `No new readings. Everything below is from ...` | The dashboard runs, but its numbers are old. Wait a few seconds. If it stays, close the dashboard's window and start it again |
| The browser shows nothing at all at `http://127.0.0.1:8780/` | The dashboard is not running, or uses another port. Its window names the address |

Restarting the dashboard does not stop the models. A project that has the card keeps it, if its program calls or renews within 60 seconds.

## The server does not start

| What you see | What to do |
|---|---|
| `Port 8080 is already in use by NAME (pid ...). Close it or change router_port in config.json.` | Close that program. Or set another `router_port` and restart the dashboard |
| `llama-server not found at ...` | `server_exe` in `config.json` names a file that is not there. Correct it and restart the dashboard |
| `llama-server did not answer within 45 seconds and was stopped.` | Look at the last lines of the server output under **Log** |
| `llama-server exited during startup (code ...).` | The same. Often a flag in `models.ini`, in the project's file or in `extra_args` that this build does not know |

## A model does not load

| What you see | What to do |
|---|---|
| **File missing**, or `the file for ... is missing` | The file is not where `models.ini` says. Put it back, or correct the path in `models.ini` |
| `model ... is not in models.ini` | The name in the project's file is not the one in `models.ini`. Compare them letter by letter. For a new file, press **Rescan folder** under **Models** |
| `could not create models.ini: cannot read the models folder ...` in the log | `models_dir` in `config.json` names a folder that is not there. Correct it and restart the dashboard. It then makes `models.ini` |
| A new `.gguf` file is not in the list | Press **Rescan folder** under **Models**. Then restart the server |
| **Failed**, or `... failed to load (exit code ...). It may not fit in memory: try a smaller context.` | Press **Will it fit?**. Lower the context, use one slot, or unload another model. If it should fit, read the server output under **Log**, with the filter **Problems** |
| `... did not finish loading within ... seconds.` | Large files take long the first time. Raise `load_timeout_s` in the project's file |

`Will it fit?` needs `llama-fit-params`, which comes with llama.cpp. If the page says that it cannot be started, put `llama-fit-params.exe` beside `llama-server.exe`, or give its path as `fit_exe` in `config.json`.

## "Not ready"

The models are not as the profile asks. The message says what is different. **Check** on a profile compares it again, and changes nothing.

| What it says | What to do |
|---|---|
| `Profile '...' is not the one set up. Press Set up.` | Another profile, or none, is set up now. Press **Set up** |
| `... has context ..., less than the ... asked for.` or `... has ... slots, not the ... asked for.` | The model was loaded with other settings. Press **Set up** again |
| `... failed the test generation` | The model loaded but wrote nothing. Unload it and load it again. If it happens again, the server output under **Log** says why |
| `... gave ... tokens per second in the test, less than the ... asked for.` | Look for spilled memory, below, and for other programs that use the card. Or `min_tps` in the project's file is set too high |

## It is slow

| What you see | What to do |
|---|---|
| `... of shared system memory: it did not fully fit on the card and will run slowly`, or **does not fully fit on the graphics card** | This is spilled memory: part of the model is in the PC's own memory, which is much slower. Lower the context, use fewer slots, unload another model, or close other programs that use the card. Then load the model again |
| **is writing much slower than usual** | Look for spilled memory first. Then for a game, a browser or another model server on the same card. If it is neither, unload the model and load it again |
| **The graphics card is almost full** | Close other programs that use the card, or lower the context of a model, before something spills |
| **takes long to read its prompts** | Check that the whole model is on the card: no `gpu-layers` limit in its flags, and no spilled memory |
| **reads nearly every prompt from the start** | The program puts text that changes at the start of its prompts. Put the fixed part first, word for word the same each time |
| **Another model server is using the same graphics card** | Stop the other one if you do not need it now |
| **Requests are waiting for a free slot** | See the next part |

These lines are under **Worth knowing** on the Overview, each with its numbers and what to try.

## Requests wait for a slot

A slot answers one request at a time. When all slots are busy, the next request waits. That is not a fault.

- If your program sends one request after the other, one slot is enough. Something else is using the model too; the calls under **Performance** show it.
- If it sends several at once, press **Change slots** in the notice and give the model one more. Each slot adds its own context to the memory, so look at the fit before you save.

## "Not answering", or no output

- **Reading prompt**: the model reads and has not written yet. A long prompt takes a while. This is normal.
- **Not answering**: the process is there but does not reply. Some builds of llama-server say nothing while they read a long prompt. Wait a minute. If it stays, press **Stop server** and then **Start server**.

## The server crashed

The page says **Server stopped unexpectedly**.

1. Look under **Log** at the last lines of the server output.
2. Press **Start server**, or **Set up** on the profile.
3. If it happens again with the same model, lower its context.

For a project with `auto_restart = true` the dashboard does this itself while the project has the card. After 3 tries it gives up and says so. See [Projects](projects.md#auto_restart).

A request that was running at the crash is lost. The dashboard never sends it again.

## A project does not get the card

| What you see | What to do |
|---|---|
| **Needs your Allow** | Press **Allow** at the top of the page |
| `You pressed Stop. Waiting for you to press Allow or Start.` | Press **Start server** to let everyone on, or **Allow** for this one |
| **Waiting for the card** | Another project has it. **Queue for the card** under **Projects** says which. Wait, or press **Release** there |
| `A llama-server is running on watched port(s) ...` | The project's `blocked_by` names that server. Stop it, or change `blocked_by` |
| The program gets status 409 | It does not have the card. See [what 409 means](api.md#what-409-means) |
| The program gets status 403 | The header `X-Llama-Dash: 1` is missing |
| The project has a red note: its file could not be used | The note says what is wrong in the `.toml` file. Correct it and save |
| The project has a warning: a key `means nothing and is left out` | A name in the `.toml` file is misspelled or in the wrong place, so that setting has no effect. The warning gives the line |

## A call was refused or cut short

- **rejected**: most often the prompt is longer than the context. Send less, or raise the context.
- **cut short**: the context was full before the answer was done. The text is not complete.
- **cancelled**: the program that asked went away before the end.

## Where the logs are

In the `logs` folder, beside `config.json`: `launcher.log` for what the dashboard did, and `llama-server.log` for what the server wrote. [Setup](setup.md#where-things-are) lists every file.

**Log** on the page shows both logs, with filters and a search.

If the server was started by another program, its output goes elsewhere and the page says so. Stop it and start it from the dashboard to see it here.
