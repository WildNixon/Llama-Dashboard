# G6 artifacts: The new page

## What is under test

The program `llama-dash` as a client on this machine sees it: over HTTP, through its files and its processes. The behaviour is written in `docs/API.md`, the shapes in `crates/dash-types/src/lib.rs`, the stand-in for llama-server in `docs/FAKE_LLAMA.md`. This file pins which part of them the lane proves.

## The command

    cargo build --release --workspace

leaves `target/release/llama-dash` and `target/release/fake-llama-server`. The lane starts them itself: a fresh data folder inside `GYM_RUN_DIR` with its own `config.json` (`server_exe` the fake server, free ports), `models.ini` naming small files, and whatever projects it needs. It stops what it started.

## What must hold

- PAGE-01: in Chromium, each action of the old page can be done on the new one and has its effect on the server.
- PAGE-02: no sideways scroll at 390 px; every control is reached and used by keyboard alone, with visible focus; text contrast is at least 4.5 to 1.
- PAGE-03: charts draw stored history with gaps as gaps; percent of the speed limit; comparing two runs.
- Hooks for the lane: controls carry `data-act="<action>"` and, where one belongs to an item, `data-id="<id>"`. Actions: `start stop load unload unload-all rescan settings-open settings-save profile-apply profile-check watched-stop allow deny release confirm cancel fit probe bench-start bench-cancel compare`. Views are at `#now #projects #calls #history #tools`.

## A unit

One behaviour named above, driven once with inputs the grader chose. The grader decides the inputs; the builder does not see them before the counted run.

## Amendment 1, 2026-12-24 (no counted data exists)

The page is built by `bash crates/dash-ui/build.sh` BEFORE `cargo build --release --workspace`, which embeds it (question 4). Inputs carry `data-field`: `ctx`, `slots`, `model`, `prompt`, `profile`, `a` and `b`, as the grader reads it (question 1). `data-id` of a profile is `project/profile` (question 26).

## Amendment 2, 2026-12-24 (no counted data exists; the user brought a new design)

- The page follows `docs/DESIGN.md`. Views are at `#overview #models #performance #projects #tools #log`; `#now` opens Overview, `#calls` and `#history` open Performance.
- PAGE-04: the redesign's features are there and true: the four headline figures; the context bar's parts add up to the slot's context and agree with `/api/state`; model search and the Loaded and Vision filters; the settings panel shows whether a changed context or slot count fits, before saving; the notice about requests waiting for a slot, with its button to that model's settings; the slot timeline; the reading time, reuse, peak context and draft tiles; the log's filters, search and Follow; what the dashboard did.
- Its data is as `docs/API.md`, "The last 15 minutes, live", says.
- New hooks: `data-tab="<view>"` on tabs, `data-act` `advice-open advice-hide follow settings-reset`, `data-field` `model-search log-search range`, `data-filter` `all loaded vision`, `data-logf` `all bad load req`. Start and Stop may be one place that shows the action that applies. All older hooks stand.
