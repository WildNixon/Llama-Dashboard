# G5 artifacts: Overnight

## What is under test

The program `llama-dash` as a client on this machine sees it: over HTTP, through its files and its processes. The behaviour is written in `docs/API.md`, the shapes in `crates/dash-types/src/lib.rs`, the stand-in for llama-server in `docs/FAKE_LLAMA.md`. This file pins which part of them the lane proves.

## The command

    cargo build --release --workspace

leaves `target/release/llama-dash` and `target/release/fake-llama-server`. The lane starts them itself: a fresh data folder inside `GYM_RUN_DIR` with its own `config.json` (`server_exe` the fake server, free ports), `models.ini` naming small files, and whatever projects it needs. It stops what it started.

## What must hold

- NIGHT-01: with `auto_restart` and an active lease, killing the server brings the profile back, and the 4th crash in a run ends the lease as `failed`. Without it nothing restarts. Stop never causes a restart.
- NIGHT-02: awake requests follow leases. On Linux the platform layer writes its state to the file named by `LLAMA_DASH_AWAKE_FILE` (`on` or `off`), so a lane can see it.
- NIGHT-03: a watched server started during a run gives a run event and a notice. Spill: on Linux, `LLAMA_DASH_FAKE_GPU` names a JSON file `{"gpus": [Gpu], "memory": {"<port>": [dedicated, shared]}}`, read again each time.
- NIGHT-04: each run has a report whose numbers equal the ledger's.

## A unit

One behaviour named above, driven once with inputs the grader chose. The grader decides the inputs; the builder does not see them before the counted run.

## Amendment 1, 2026-12-24 (no counted data exists; a dry run showed the need)

A report's sums are over the rows with `tokens_known` true (see G3's amendment of the same day). `RunSummary.unknown_tokens` is the number of the run's other rows, and the page says how many calls the sums leave out when it is not 0. `RunSummary.calls` still counts every row.
