# Dry run 1: what the real program did

From the independent grader, on `claude/rust-1.0` at `2e103fb` or later, 2026-12-24. Uncounted. Seen from the outside only. **G1 and G4 had no miss** in my runs, and G2 none in the building session's.

## Faults of the program

| # | Unit | What was sent | What was seen | What the contract says |
|---|---|---|---|---|
| 1 | G3-COUNTS, G8-COUNTS, G5-REPORT | streamed calls whose client left after 6 pieces (30 prompt words) | rows with 0, 0, 0 and no `tokens_known`; a run's summary has no `unknown_tokens` | G3 amendment 1, G5 amendment 1. Not built yet. The missing 10 prompt and 4 output tokens in G5-REPORT are this one call |
| 2 | G3-CAUGHT-UP, both builds | 3 calls, then a SIGTERM of the dashboard as soon as their rows showed, 6 more calls at once, a restart 3.5 s later | the six caught-up rows stand BEFORE the three older ones: tasks 13 to 18, then 10 to 12 | `/api/calls` is oldest first |
| 3 | G7-SLOW | 14 calls of 1200 tokens at 600 tok/s out and 20000 in, then 6 calls at 100 and 1500 | `speed_limit_drop` only. Never `slow_output`, never `slow_prompt` | both keys in "Findings"; reading 23, confirmed |
| 4 | G7-BENCH-KEEP | a speed test with the default tests on a profile with `ctx = 1024` | 4 results: baseline, cache type, ngram-mod, 2 slots. No context test | "Default tests: context at 75%, ..." |

**More on 2.** A row read live ends about 0.1 s before the ledger's time, a caught-up one about 0.9 s before. Each is inside the 2 s allowed, but the two clocks differ by 0.8 s, so calls close to the restart change places. A call could also be put in the run before its own.

**More on 3.** Also tried, each without either finding:

| Usual calls | Slow calls | Speeds out | Speeds in |
|---|---|---|---|
| 14 | 24, with 1.2 s between them | 600, then 100 | 20000, then 1500 |
| 40 | 12 | 600, then 100 | 20000, then 1500 |
| 30 | 6 | 200, then 30 | 4000, then 300 |

If the usual speed is taken only from calls older than 15 minutes, no fresh server can ever show these two. That is a guess from the outside.

**More on 4.** With `ctx` 2048, 4096 and 16384 the context test is there (1536, 3072, 12288). So small contexts seem to be left out on purpose. If that is wanted, write the limit into `docs/API.md` and the lane will use a larger context. Until then it is a miss.

## Undocumented, no fault claimed

- `low_reuse` stayed silent for 16 prompts of 900 tokens (nothing shared, 29 s of reading in all) and for 64 prompts read at 20000 tok/s. It came for 26 prompts of 1000 tokens, and now for 16 of 1500 at 2500 tok/s. A line in `docs/API.md` on when it speaks would help its users.

## Mistakes of the lanes, now fixed

| Unit | What was wrong | Fix |
|---|---|---|
| G6-TOOLS | the answer was real and whole (33 kB); the lane cut it at 20 kB before reading it | reads it whole |
| G6-FOCUS | two text fields in a closed section were taken for visible | sections are opened, and their contents are now judged as well |
| G6-GAPS | an axis tick that fell inside the gap was taken for a curve. It came and went with the time of day | upright lines are not curves |
| G3-STATES | the lane stopped looking 4 s after the call, too soon for three readings. The program was right: `idle` from about 1 s after the end | looks for 6.5 s |
| G5-SPILL | there WAS a notice ("1400 MiB of model memory does not fit on the card ..."); the lane wanted the word "spill" | the planted amount is enough |
| G5-RUN-LIVES-ON | the 32 is the set-up's test generation from before the kill, not a new one: nothing was generated after the return. It stood in the wrong place because of fault 2 | calls are counted; the order is now checked in G3 |
| G7-LOW-REUSE | the prompts were read at 20000 tok/s, so repeating them cost no time | 16 prompts of 1500 tokens at 2500 tok/s |

## What G8-REAL needs

Three environment variables with absolute paths, set for the counted run:

| Variable | What it names |
|---|---|
| `LLAMA_REAL_B9524` | the `llama-server` program of b9524, built with router mode |
| `LLAMA_REAL_B13681` | the same of b13681 |
| `LLAMA_REAL_MODEL` | a small GGUF that both builds load, with a tokenizer and a trained context of at least 2048 |

- The program files must be called `llama-server`: the dashboard knows them by that name.
- They must start without extra settings, so keep their shared libraries beside them, or set `LD_LIBRARY_PATH`.
- Processor only. The lane loads the model with a context of 2048 and one slot, and has 90 s for it.
- Random weights are fine. The lane sends 6 calls and one prompt that is too long, and compares the rows with the server's own `timings`.
- These two units are optional: without the files they are reported as not driven and decide nothing. This part has only been tried on the fake server.

# Dry round 3, on `e126712`

G2 to G8 say PASS here (G8 without the real builds). **G1 said FAIL once**, for one of the project's own tests:

- `a_queue_forms_and_shows_in_metrics` (`crates/fake-llama/tests/server.rs`, line 168) fails by chance: `ledger[0]["task"] < ledger[3]["task"]` does not always hold. Run alone on a quiet machine it failed 6 times in 15. So G1-TESTS passes or fails by luck.
- Seen from outside: when several calls arrive at once, the call that ends first need not have the lowest task number. Either the test expects an order nobody promises, or the fake server gives a free slot to a call that came later. `docs/FAKE_LLAMA.md` says only that requests queue. The lanes do not depend on the order.
- The lane is right to fail on it, and is not changed. Please fix it before the counted run of G1.

**Settled, 2026-12-24:** the test was wrong and the fake server right: calls sent at one instant may swap places. The test now sends them one after another. Checked by the grader after the merge: 40 of 40 alone, and 8 of 8 for the whole file. G1 no longer has to wait for it.
