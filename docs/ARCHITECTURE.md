# Architecture for 1.0

A single Rust program for Windows, `llama-dash.exe`, that any project on the PC can use to run local models. The model engine stays llama.cpp (C++), run as a separate program. Everything we write is Rust, including the web page.

## Projects come first

Nothing about Novel Foundry or Shiro is built into the program. Each project is a file in `projects\`:

```toml
# projects/novel-foundry.toml
name = "Novel Foundry"
engine = "b9524"                 # which llama.cpp build to use
auto_restart = false             # overnight crash recovery, off unless you turn it on
allow_unattended = false         # false: you must press Allow before it takes the GPU
blocked_by = ["shiro"]           # refuse to start while these watched servers are up

[profile.foundry-e2b]
models = [
  { role = "writer", id = "MN-12B-Mag-Mell-R1-Q4_K_M", ctx = 16384, slots = 1 },
  { role = "grader", id = "gemma-4-E2B-it-Q4_K_M",     ctx = 32768, slots = 1 },
]

[profile.foundry-volume]         # whole-volume reads, grader alone on the card
models = [{ role = "grader", id = "gemma-4-E2B-it-Q4_K_M", ctx = 81920, slots = 1 }]
```

A chatbot, a coding helper or an image-captioning job is another file with its own models, context, slots and flags. Adding a project needs no code change.

**Sharing one graphics card.** Only one project holds the card at a time, through a **lease**. A second project waits in a visible queue, or is refused with the name of the holder. Leases expire if the project stops responding. Two projects can share a lease only if they ask for the same profile.

**You outrank every project.** Your buttons always work. If a press would disturb the project holding the card, the page names it and asks you to confirm first.

**Knowing whose call it was.** The llama.cpp log does not say who sent a request. There are two ways to tell:

| Route | How calls are credited | Trade-off |
|---|---|---|
| **Direct** (as today, port 8080) | To whichever project holds the lease | No change to your projects, and calls continue if the dashboard closes |
| **Gateway** (optional, `8780/gw/<project>/v1`) | Exactly, per project | Also gives true first-token time and lets a project ask for "writer" instead of a file name. Calls stop if the dashboard stops |

## Wiring diagram

What runs, which port it uses and what travels on each line. Solid lines carry requests. Dotted lines only read.

```mermaid
flowchart TB
  subgraph PROJ["Your projects"]
    NF["Novel Foundry"]
    P2["Any other project"]
  end
  subgraph YOU["You"]
    BR["Browser page<br/>Rust, WebAssembly"]
  end
  subgraph DASH["llama-dash.exe : 8780"]
    API["Web server and API"]
    GW["Gateway, optional"]
    CORE["Core<br/>leases, server control, readings"]
  end
  subgraph ENG["llama.cpp engine"]
    RT["Router : 8080"]
    M1["Model server A<br/>port picked at load"]
    M2["Model server B<br/>port picked at load"]
  end
  SH["Watched servers<br/>Shiro : 8090-8094"]
  GPU["RTX 3080<br/>driver and Windows counters"]
  LOG[("llama-server.log")]
  CFG[("projects, config,<br/>models.ini")]
  DB[("dash.db<br/>SQLite")]

  BR <-->|"buttons out,<br/>live updates in"| API
  NF -->|"lease a profile"| API
  P2 -->|"lease a profile"| API
  NF -->|"AI calls, direct"| RT
  P2 -->|"AI calls"| GW
  GW -->|"forwards"| RT
  API --> CORE
  CORE -->|"start, stop, load"| RT
  RT --> M1
  RT --> M2
  M1 --> GPU
  M2 --> GPU
  RT -->|"writes"| LOG
  CORE -.->|"follows"| LOG
  CORE -.->|"slots, every 1 s"| RT
  CORE -.->|"memory, heat, load"| GPU
  CORE -.->|"up or down, activity"| SH
  CORE -->|"reads and writes"| CFG
  CORE -->|"calls, runs, samples"| DB
```

The engine writes its log straight to a file, not through the dashboard. That is what lets models keep running when the dashboard closes, and lets it catch up on missed calls when it reopens.

## Back-end flow

Each box is an independent task. One supervisor owns the server's state, so two actions can never fight over it, and Stop can cancel work in progress.

```mermaid
flowchart TB
  REQ["Request from page or project"] --> GUARD{"Local address and<br/>header valid?"}
  GUARD -->|"no"| R403["Refused: 403"]
  GUARD -->|"yes"| KIND{"What is it?"}
  KIND -->|"read"| STORE
  KIND -->|"lease"| LEASE["Lease manager<br/>allowed? card free?"]
  KIND -->|"start, load, settings"| SUP
  KIND -->|"stop"| CANCEL["Cancel current work"] --> SUP
  LEASE -->|"busy"| QUEUE["Wait in queue"]
  QUEUE -->|"card freed"| LEASE
  LEASE -->|"granted"| FIT{"Will it fit?<br/>llama-fit-params"}
  FIT -->|"no"| RNO["Refused, with the numbers"]
  FIT -->|"yes"| SUP["Supervisor<br/>one action at a time"]
  SUP -->|"starts and stops"| ENGINE["llama.cpp"]
  SUP --> TEST["Test generation"]
  TEST -->|"passes: ready"| STORE

  ENGINE --> TAIL["Log reader<br/>exact calls and rejections"]
  ENGINE --> SLOT["Slot reader<br/>live progress"]
  HW["Graphics card"] --> GPUR["Card reader"]
  WATCH["Watched ports"] --> WR["Port reader"]
  TAIL --> STORE["Live state"]
  SLOT --> STORE
  GPUR --> STORE
  WR --> STORE
  STORE --> RULES["Diagnosis rules"]
  RULES --> STORE
  STORE --> DB[("SQLite")]
  STORE --> SSE["Live updates to page"]
  DB --> REP["Run reports and history"]
```

## Server states

```mermaid
stateDiagram-v2
  [*] --> Stopped
  Stopped --> Starting: Start or lease granted
  Starting --> Loading: router answers
  Loading --> Testing: models loaded
  Testing --> Ready: test generation passes
  Ready --> Loading: settings or models change
  Starting --> Failed: exits or times out
  Loading --> Failed: does not fit or dies
  Testing --> Failed: no output or too slow
  Ready --> Crashed: process gone
  Crashed --> Starting: auto-restart on, under 3 tries
  Crashed --> Failed: auto-restart off, or 3 tries used
  Failed --> Starting: Start pressed
  Starting --> Stopping: Stop
  Loading --> Stopping: Stop
  Testing --> Stopping: Stop
  Ready --> Stopping: Stop
  Stopping --> Stopped: processes gone, port free
```

`Ready` can also be reached with no models loaded, for a plain Start. When the dashboard reopens and finds its server running, it goes straight to `Ready`.

## Front-end flow

The page is Rust compiled to WebAssembly (Leptos). It uses the same data types as the back end, so the two cannot drift apart without a build error.

```mermaid
flowchart TB
  OPEN["Open 127.0.0.1:8780"] --> SNAP["Fetch full state"]
  SNAP --> LIVE["Open live update stream"]
  LIVE --> ST["Page state<br/>shared Rust types"]
  LIVE -->|"stream drops"| RETRY["Banner: launcher offline<br/>retry"]
  RETRY --> SNAP
  ST --> AGE{"Data older<br/>than 5 s?"}
  AGE -->|"yes"| GREY["Grey out, show age"]
  AGE -->|"no"| VIEWS["Draw the open view"]

  VIEWS --> V1["Now<br/>server, card, models,<br/>slots, findings"]
  VIEWS --> V2["Projects<br/>profiles, lease, queue,<br/>Allow button"]
  VIEWS --> V3["Calls<br/>filter by project,<br/>rejected in red"]
  VIEWS --> V4["History<br/>charts, compare runs,<br/>reports"]
  VIEWS --> V5["Tools<br/>probe, speed test,<br/>model settings"]

  V1 --> BTN["Button pressed"]
  V2 --> BTN
  V5 --> BTN
  BTN --> LOCK["Disable that button"]
  LOCK --> POST["POST to back end"]
  POST -->|"ok"| OK["Confirm"]
  POST -->|"error"| ERR["Show the reason<br/>beside the button"]
  OK --> ST
  ERR --> ST
```

## Code layout

| Crate | Job | Runs on |
|---|---|---|
| `dash-types` | Shared data types, used by server and page | Everywhere |
| `dash-engine` | llama.cpp client, log parser for each build, fit estimates | Everywhere |
| `dash-platform` | Windows calls: processes, ports, card memory, keep-awake | Windows, with a fake for tests |
| `dash-core` | Supervisor, leases, readers, rules, database | Everywhere |
| `dash-server` | `llama-dash.exe`: API, gateway, built-in page | Windows |
| `dash-ui` | The web page | Browser |
| `fake-llama` | Pretend llama-server that replays recorded output | Tests |
| `dash-lab` | Interpretability tool built on Candle. Reads the same GGUF files, runs as a separate program | Windows |

Main libraries: axum and tokio (web server), rusqlite (database, built in), windows and nvml-wrapper (system readings), leptos (page).

## What stays compatible

- `POST /api/profile/apply` with `foundry-e2b` or `foundry-e4b`, `/api/profile/ready`, `/api/calls` and the `X-Llama-Dash: 1` header keep working, so Foundry needs no change.
- Port 8080 stays the direct address for AI calls.
- `models.ini` is used as it is. `profiles.json` is imported into project files once, and the original is kept.
- The page and API still answer only on this PC. Project names are labels, not passwords: any program on the PC could claim one.

## What was tested first

A throwaway Rust test, not part of the repo:

| Question | Result |
|---|---|
| Can Rust read every call from the llama.cpp log? | Yes: 17 of 17 finished calls and 2 of 2 rejections, on b9524 and b13681, including reused tokens. The current dashboard logged 3 rows for 9 of those calls. |
| Do the libraries build for Windows? | Yes, into one 8.8 MB `.exe` that needs no Python. It was built on Linux and **has not been run on Windows**. |
| Can the lab see inside a GGUF model? | Yes, on a small uncompressed test model: attention for all 12 layers, with predictions matching llama.cpp. Your models are not tried yet. |
| Does the page build? | Yes: a minimal page is 1.2 MB before compression. |
