# G3 artifacts: True numbers

## What is under test

The program `llama-dash` as a client on this machine sees it: over HTTP, through its files and its processes. The behaviour is written in `docs/API.md`, the shapes in `crates/dash-types/src/lib.rs`, the stand-in for llama-server in `docs/FAKE_LLAMA.md`. This file pins which part of them the lane proves.

## The command

    cargo build --release --workspace

leaves `target/release/llama-dash` and `target/release/fake-llama-server`. The lane starts them itself: a fresh data folder inside `GYM_RUN_DIR` with its own `config.json` (`server_exe` the fake server, free ports), `models.ini` naming small files, and whatever projects it needs. It stops what it started.

## What must hold

- DATA-01: 100 mixed calls (short, long, streamed, parallel, repeated prompts, refused, disconnected) on each build give exactly the ledger's 100 rows, with equal prompt, reused and output counts.
- DATA-02: a refused prompt has its row and reason within 2 s.
- DATA-03: during a long prompt no reading says `idle`; `reading`, `generating`, `idle` and `not_answering` each appear when they should.
- DATA-04: calls made while the dashboard is down appear once each when it returns, with end times within 2 s of the ledger; so do calls around a SIGKILL.
- DATA-05: `State.time` moves with each reading; `dash.db` holds the calls; the log is rotated at its limit.

## A unit

One behaviour named above, driven once with inputs the grader chose. The grader decides the inputs; the builder does not see them before the counted run.

## Amendment 1, 2026-12-24 (no counted data exists; a dry run showed the need)

When a client leaves in mid-answer, neither real build logs how many prompt or output tokens that call had: only the sum it held, on the `release` line (seen in `crates/dash-engine/tests/logs/*-hard.log`). The split cannot be had from the log, and 0 would be false. So:

- Such a call still gives exactly one row, `status` `cancelled`, with the right model, task and end time.
- Its row has `tokens_known` false, unless its counts are exact. A row with `tokens_known` true must equal the ledger in all three counts. Every call that is not cancelled or failed must have `tokens_known` true.
- The page and the report never show a count of a row with `tokens_known` false as a number: they say it is not known.

