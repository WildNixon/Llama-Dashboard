# Architecture

How `llama-dash.exe` is built, for whoever changes it. What it does, seen from outside, is in [API.md](API.md). How the page looks is in [DESIGN.md](DESIGN.md). How to use it is in the [guides](guide/setup.md).

It is one Rust program with the page inside. llama.cpp stays a separate program that it starts and watches. No project is named in the code: each is a file in `projects/`.

## What runs where

Solid lines carry requests or writes. Dotted lines only read.

```mermaid
flowchart TB
  P["Projects' programs"]
  B["Browser: the page<br/>dash-ui, WebAssembly"]
  subgraph DASH["llama-dash.exe, 127.0.0.1:8780"]
    API["API and page<br/>dash-server"]
    GW["Gateway /gw/"]
    CORE["Core: leases, supervisor,<br/>readers, live state<br/>dash-core"]
    DBT["Store thread<br/>dash-data"]
  end
  subgraph ENG["llama.cpp"]
    RT["llama-server as router, :8080"]
    M["One process for each<br/>loaded model"]
  end
  FIT["llama-fit-params"]
  LOG[("logs/llama-server.log")]
  FILES[("config.json, models.ini,<br/>projects/, profiles.json")]
  DB[("dash.db")]
  OS["Windows and the<br/>NVIDIA driver"]
  W["Servers on<br/>watched ports"]

  B -->|"buttons"| API
  API -->|"state, once a second"| B
  P -->|"leases"| API
  P -->|"calls, exact project"| GW
  P -->|"calls, direct"| RT
  API --> CORE
  GW --> CORE
  GW -->|"passed on"| RT
  CORE -->|"start, stop, load"| RT
  RT --> M
  RT -->|"writes"| LOG
  CORE -->|"asks for an estimate"| FIT
  CORE --> DBT
  DBT --> DB
  CORE -->|"reads, and saves settings"| FILES
  CORE -.-> LOG
  CORE -.->|"models, slots"| RT
  CORE -.->|"processes, ports, card"| OS
  CORE -.-> W
```

llama-server writes its log straight to a file, not through us, and is started so that it outlives us. That is why models go on running when the dashboard closes, and why calls made meanwhile are found later.

## The crates

| Crate | Job |
|---|---|
| `dash-types` | the data shared by program and page. Field names are the JSON names, so the two cannot drift apart |
| `dash-engine` | talks to llama.cpp: HTTP client, log parser for b9524 and b13681, `models.ini`, fit estimates. No state |
| `dash-platform` | everything asked of the operating system: processes, ports, card, staying awake. Windows for use, Linux and a fake for tests |
| `dash-data` | SQLite, statistics, findings, run reports, speed-test decisions. Knows nothing of llama-server or HTTP |
| `dash-core` | brings these together: supervisor, leases, projects, readers, recovery |
| `dash-server` | `llama-dash.exe` itself: the API, the guard on every request, the gateway, the page compiled in |
| `dash-ui` | the page, in Leptos |
| `dash-lab` | a program of its own: attention, entropy and logit lens of a GGUF file for one prompt, on Candle. It draws only after its predictions match llama.cpp's |
| `dash-setup` | the installer and updater, `llama-dash-setup.exe`, and what goes into the zip (`pack.py`) |
| `dash-test` | what the server's tests share. Never part of the program |
| `fake-llama` | the stand-in for llama-server in tests. See [FAKE_LLAMA.md](FAKE_LLAMA.md) |

`dash-ui` and `dash-lab` are not in the workspace and are built on their own: one targets the browser, the other needs Candle. `crates/dash-ui/build.sh` or `crates/dash-ui/build.ps1` comes before the program, which takes in what they leave in the `dist` folder beside them.

## The parts of the core

File names here are in `crates/dash-core/src/`.

- **The supervisor** (`supervisor.rs`) runs every action that changes the server, one at a time, in order. Stop cancels the running action and all those queued before it, then takes its turn. So two actions never fight over the server, and Stop never waits for a load.
- **The readers** each look at one thing and write it into the live state (`live.rs`): the models with their slots, the processes, the card and the watched ports once a second, the log four times a second. A fault in one is logged and does not hold up the others.
- **The live state** goes out about once a second, and after each action, to every open page. The page holds no truth of its own.
- **The store** has a thread of its own, so a slow disk does not hold up a reading.

The server is in one of five phases:

```mermaid
stateDiagram-v2
  [*] --> Stopped
  Stopped --> Starting: Start, or a setup
  Starting --> Running: it answers
  Starting --> Crashed: it exits or never answers
  Starting --> Stopped: Stop
  Running --> Stopping: Stop, or another setup
  Stopping --> Stopped: all its processes are gone
  Running --> Crashed: its process is gone
  Crashed --> Starting: Start, a setup, or recovery
  Stopped --> Running: a server is found on the port
  Crashed --> Running: a server is found on the port
```

## How a call goes through

```mermaid
sequenceDiagram
  participant P as Program
  participant G as Gateway
  participant S as llama-server
  participant L as Log file
  participant R as Log reader
  participant D as dash.db
  P->>G: POST /gw/project/v1/...
  G->>G: does the project hold the card? role to model
  G->>S: the same request, once
  S-->>G: answer, piece by piece
  G-->>P: passed on unchanged
  S->>L: task, tokens, times
  R->>L: every 250 ms
  R->>D: one row, with the place reached in the log
  G->>D: exact project and first-token time, onto that row
```

A call straight to port 8080 takes the same way without the gateway. It is credited to the project that holds the card when it ends.

The row and the place in the log are saved in one transaction. So a crash of ours neither loses nor repeats a call. If the log cannot be read, calls are worked out from the server's counters, and the page says so.

## How a lease goes through

```mermaid
flowchart TB
  ASK["POST /api/lease"] --> OK{"Profile known,<br/>model files there?"}
  OK -->|"no"| ERR["Error"]
  OK -->|"yes"| BL{"A blocking<br/>server is up?"}
  BL -->|"yes"| REF["refused"]
  BL -->|"no"| Q["queued"]
  Q -->|"card free"| AL{"Allow needed?"}
  AL -->|"yes"| NA["needs_allow"]
  NA -->|"Allow"| PREP
  NA -->|"Deny"| REF
  AL -->|"no"| PREP["preparing<br/>a run is opened"]
  PREP --> SUP["In the supervisor's turn:<br/>look for blockers again, estimate,<br/>start, load, test generation"]
  SUP -->|"not ready"| FAIL["failed"]
  SUP -->|"ready"| ACT["active"]
  ACT -->|"release"| REL["released"]
  ACT -->|"silent too long"| EXP["expired"]
  ACT -->|"Stop, crash,<br/>another setup"| FAIL
  FAIL --> NEXT["The run is closed, its report<br/>written, the next in line<br/>gets the card"]
  REL --> NEXT
  EXP --> NEXT
```

The rules of the queue (`leases.rs`) are pure functions of what was asked and the time, so they are tested without a clock. The book of leases is saved in `dash.db`. After a restart the holder keeps the card if its setup still runs, and gets a short while to renew.

A page action that would disturb the holder is asked about twice: when it comes, and when its turn in the supervisor comes, because the card may have changed hands in between.

## How a crash goes through

```mermaid
flowchart TB
  C["The process reader finds<br/>the server's process gone"] --> K["Its left-over model<br/>processes are ended"]
  K --> H{"Does an active lease<br/>hold the card?"}
  H -->|"no"| SHOW["The page says so.<br/>Nothing starts by itself"]
  H -->|"yes"| AR{"auto_restart?"}
  AR -->|"no"| F["Lease failed, run closed"]
  AR -->|"yes"| T{"Tries left?"}
  T -->|"yes"| W["Wait, start, load, test"]
  W -->|"ready"| GO["Lease goes on.<br/>The restart is in the run's report"]
  W -->|"not ready"| T
  T -->|"no"| G["Lease failed,<br/>server stopped"]
```

A crash during a setup makes that setup fail, and it says why. Stop never leads here.

When the dashboard itself ends, the server does not notice. The next dashboard finds the server on its port, goes on in the log where the last one stopped, and continues the run.

## What to keep in mind

- Whoever needs both locks takes the book of leases first, then the live state.
- Process numbers are used again by the system. A process is always its number together with its start time.
- "Not known" is never written as 0.
- Project names are labels, not passwords: any program on this PC can claim one.
