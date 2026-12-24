# G7 artifacts: Diagnosis and speed

## What is under test

The program `llama-dash` as a client on this machine sees it: over HTTP, through its files and its processes. The behaviour is written in `docs/API.md`, the shapes in `crates/dash-types/src/lib.rs`, the stand-in for llama-server in `docs/FAKE_LLAMA.md`. This file pins which part of them the lane proves.

## The command

    cargo build --release --workspace

leaves `target/release/llama-dash` and `target/release/fake-llama-server`. The lane starts them itself: a fresh data folder inside `GYM_RUN_DIR` with its own `config.json` (`server_exe` the fake server, free ports), `models.ini` naming small files, and whatever projects it needs. It stops what it started.

## What must hold

- DIAG-01 to DIAG-06, by "Findings", "Probe", "Speed test", "Gateway" and `GET /api/reuse` in `docs/API.md`, including: a planted cause gives its finding and a healthy server gives none; a speed test where nothing is better says to keep the settings; the original setup is back after a test, a cancel and a failure; a gateway call is one row with the right project; the gateway's bytes equal the server's.

## A unit

One behaviour named above, driven once with inputs the grader chose. The grader decides the inputs; the builder does not see them before the counted run.

## Amendment 1, 2026-12-24 (no counted data exists)

The fake server takes `draft_accept` (0 to 1, default 0 = no drafting): each call then drafts tokens, the given share is accepted, the log carries the real build's draft lines, and the ledger rows have `draft` and `draft_accepted`. `Call.draft_tokens` and `draft_accepted` equal the ledger's, and are null when there is no drafting (question 2, DIAG-06).
