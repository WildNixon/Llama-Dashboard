# Questions from the grader

From the independent grader session, on the contracts G1 to G8 and G10 as pinned in `gym/prereg/`. Each line has the question and the reading the lanes use until the contract's owner answers. Where a reading is wrong, the contract is amended, pinned again, and the lane is changed by a dated amendment, before counted data.

**Status, 2026-12-24:** questions 1 to 34 are answered in `ANSWERS.md` and in the contracts' amendments, and the lanes and preregs follow them. The text below is kept as it was asked, so a reading here that an answer replaced (2, 5, 6, 26) is history. **Open:** G10a to G10j.

## Can block a lane

1. **G6: how does a lane find the inputs?** The contract names hooks for buttons, not for inputs. *Reading:* an input carries `data-field`: `ctx` and `slots` (settings), `model`, `prompt`, `profile` (tools), `a` and `b` (the runs to compare). Without it, the first visible input whose label, name or placeholder fits is used (`context`, `slot`, `prompt`, `first`/`run a`, `second`/`run b`). A drop-down's option is found by its value, else by its text.
2. **G7: how can draft acceptance (DIAG-06, P1) be driven?** `docs/FAKE_LLAMA.md` gives the fake no way to draft, so its log never has the figures. *Reading:* not graded, and listed as not covered. A key such as `draft_accept` with the real log's line would make it testable.
3. **G1: which machine runs BASE-03?** The Windows build needs the Rust target `x86_64-pc-windows-gnu` and `x86_64-w64-mingw32-gcc`. *Reading:* where they are missing the unit is not driven and the lane says STARVED, never PASS. The counted run needs a machine that has them.
4. **G6 and G8: what builds the page and the lab?** `dash-ui` and `dash-lab` are outside the workspace, so the contract's command builds neither. *Reading, page:* whatever `GET /` serves after the contract's command. *Reading, lab:* the lane runs `cargo build --release --manifest-path crates/dash-lab/Cargo.toml` and takes `dash-lab` from that crate's `target/release` or the workspace's.

## Two readings are possible

| # | Lane | Question | Reading used |
|---|---|---|---|
| 5 | G1, G3 | Is the ledger's `prompt` every prompt token, or only the new ones? | Either. The lanes count the words they send and use the ledger's `reused`, `out` and `ended` |
| 6 | G3 | What is `prompt_tokens` of a refused call? The type says new tokens processed, which is 0 | Not judged. `out_tokens` and `reused_tokens` must be 0 |
| 7 | G1, G3 | Are the ledger's `started` and `ended` unix seconds? | Yes |
| 8 | G1 | How are the real log samples told apart by build? | The file's or folder's name contains `9524` or `13681` |
| 8a | G1 | From when does `crash_after_calls` count? | From the router's start |
| 9 | G1 | Which log lines must have the real shapes? | Those about requests: launch, prompt time, output time, total time, release, refusal. Numbers, padding and the `[port]` prefix are ignored |
| 10 | G3 | On b9524 `/slots` is silent during a prompt. Is that `reading` or `not_answering`? | Either, but never `idle`. On b13681 it must be `reading` |
| 11 | G3 | Which table of `dash.db` holds the calls? | Any table with a column whose name contains `model` and exactly as many rows as there were calls |
| 12 | G3 | What is the kept old log called? | Any `llama-server*` in `logs/` beside `llama-server.log`; exactly one |
| 13 | G4, G5 | Is there a smallest `ttl_s`? | No: 3 and 4 seconds are honoured as given, to about 2 s |
| 14 | G4, G5 | Are the set-up's test generations calls of the run? | Yes. They reach a model while the run is open, so they are rows and are in the run's sums |
| 15 | G4 | Does an unknown project in `POST /api/lease` answer `ok: false`? | Yes |
| 16 | G4 | `server/start` "with a different setup" asks for a confirm, but its body names no setup | Not driven |
| 17 | G5 | What does the phase say after the 4th crash? | `stopped` or `crashed`; no new process either way |
| 18 | G5 | How soon after its wait must a restart be complete? | Within 8 s of the 2, 10 or 30 s wait, reload and test included |
| 19 | G5 | How are run events and notices recognised? | A watched server's names the port. A spill's event contains `spill` or `shared`; its notice `spill` or the planted amount |
| 20 | G7 | How is the context named in a speed test's `tests`? | `{"setting": "ctx", "value": "768"}`, per slot, as in the settings |
| 21 | G7 | Is the thrown-away sample one of `repeats`, or extra? | Either: at least 2 samples must remain |
| 22 | G7 | Does a speed test by the project that holds the card need `confirm`? | The lane sends `"confirm": true` and judges the setup afterwards, not the lease |
| 23 | G7 | From how many calls on do `slow_output`, `slow_prompt`, `speed_limit_drop` and `low_reuse` speak? | They must by 14 usual and 6 slow calls (speed a sixth or less), and by 16 long prompts with nothing shared |
| 24 | G7 | Do a probe's `alternatives` include the chosen token? | Either; entropy is taken over all candidates once |
| 25 | G7 | "The gateway's bytes equal the server's": two calls never have the same times | Bytes are compared with ids and numbers masked, the text unmasked |
| 26 | G6 | What is `data-id` of a profile? | `project/profile`, or the bare name |
| 27 | G6 | How is a chart's gap seen? | Charts are SVG. A curve must have no ink in the middle of the missing stretch |
| 28 | G6 | Is the speed limit's bandwidth over size in GB or GiB? | Either: 8 percent is let through |
| 29 | G8 | How close must the lab be to llama.cpp? **Answered** by amendment 1 of the contract: 0.05 | 0.03 off passes, 0.08 off and another prompt's predictions are refused |
| 30 | G8 | What is a refusal by `dash-lab`? | An exit code other than 0, and neither `lab.json` nor `lab.html` written |
| 31 | G8 | Is the lens given for each block's output, with the final norm applied? | Yes: `layers` entries, likeliest token first |

## G10, the clean-up

| # | Question | Reading used |
|---|---|---|
| G10a | What form has a review? | A new `.md` in `docs/reviews/` with a line `Reviewer: ...`. Each finding starts with an id (`F1`), and its text says `fixed` or `answered` |
| G10b | What form has `docs/progress/cleanup.md`? | A table `| what | before | after |` in the same unit, with all six: idle processor time, idle memory, .exe size, page size, start time, 30-day history |
| G10c | When is a claimed gain "there when measured again"? | When at least half of it is measured in the lane |
| G10d | What counts as noise? | 0.15 percent of a core, 1 MiB, 25 ms at start, 8 ms for four histories. Sizes have none |
| G10e | Which `.exe`? | The Linux `llama-dash`: the lane cannot run a Windows one |
| G10f | How does the lane get 30 days of history? It must not read the code | It runs the old program, copies the rows of `dash.db` back in time, and gives both programs the same file. If `/api/history` then shows values on fewer than 20 of 30 days, the unit is "not driven", not failed. A documented way to fill it would be safer |
| G10g | Which docs may name things that are gone? | Records: `docs/ACTION_PLAN.md`, `docs/progress*`, `docs/reviews`, `docs/handoff`, `docs/research`, `docs/decisions`, and everything of the Foundry and the gym |
| G10h | When is a dependency used? | When a source of its crate names it, or its line in `Cargo.toml` has a comment that says why it stays |
| G10i | What is "on this tree" for the PASS of G1 to G8? | Since that run only `gym/series`, `gym/grades`, `gym/charts`, `docs/progress*` and `docs/reviews` changed |
| G10j | G1 and `docs/API.md` | The clean-up may not change `docs/API.md` at all, not even its wording |

## After dry round 2

**Reading 23 is replaced** by "When three of them speak" in `docs/API.md`. The grader agrees with the rule: a slow prompt that takes under a second costs nobody anything, and the thresholds are now written where users can read them. G7 checks both sides of it for `slow_prompt`: silent at 0.7 s, speaking at 2 s. Its plants for `slow_output` (50 output tokens, 6 calls) and `low_reuse` (16 calls of 1500 tokens) already met the rule.

## G6 after the redesign: how the lane finds things

`docs/DESIGN.md` makes `index.html` the reference for look, layout and wording, so the lane reads the page as that file writes it. Where the Rust page must differ, tell the grader before the counted run.

| Unit | How it is found |
|---|---|
| G6-TABS | `data-tab`; the open one has `aria-current` or `aria-selected`; the address becomes `#<view>` |
| G6-LEASES | Allow and Deny are visible on every one of the six tabs while a project asks |
| G6-PROFILES | `profile-apply` and `profile-check` with `data-id` `project/profile`, or without it beside a `data-field="profile"` drop-down that offers the profile |
| G6-HEADLINES, G6-CONTEXT-BAR, G6-LOG, G6-TIMELINE | the lane answers `/api/state`, `/api/events` and `/api/history` itself, with a State of the program in which some figures are changed, to new ones in each run. The page must take its data from these three |
| G6-HEADLINES | the figures as text, rounded as `index.html` rounds them (speed, seconds and GB to one decimal; MiB is fine too), the word `requests` or `waiting` after the number of those, a percent sign after the load and a degree sign after the heat. The lane draws its figures anew in each run |
| G6-CONTEXT-BAR | an element with an `aria-label` (or an SVG with a `title`) that has the four numbers reused, new, written and free. Inside it, each part is an element whose width is its share of the whole, to 0.8 percent |
| G6-FIND | a model is on show when its `settings-open` button is visible in `#models` |
| G6-FIT-PANEL | `ctx` and `slots` inputs in the panel. It gives the sentences of `docs/DESIGN.md`, "What the settings panel says about memory", word for word up to the figure, within 8 s and without saving. All four are tried, with amounts drawn anew in each run; the figure may be 0.1 GB off |
| G6-ADVICE | the words `waiting for a slot`, `waiting for a free slot` or `waited`, and the model's name |
| G6-TIMELINE | a lane is an element whose `aria-label` (or SVG `title`) names `Slot 0` or `wait`. A spell is an element inside it, placed and sized by time, to 1.5 percent |
| G6-TILES | reuse and accepted drafts as whole percents, the peak as a number, and the words `reading time` |
| G6-LOG | `data-logf`, `data-field="log-search"`. With Follow on, the newest line is in view; with Follow off, the box stays where it was scrolled |
| G6-GAPS | `data-field="range"` offers a choice with `24` or `1 day` in its text, as a drop-down or as buttons |
| G6-LIVE | a finished queue is within 2.5 s of its real length. Events must tell of a server start and a settings change; a model load need not be among them, as in `launcher.py` |

Two things in `index.html` itself to watch when it is rebuilt:

- With a long model name, its Performance view is 456 px wide on a 390 px screen: it went away in my copy once buttons could wrap, so the model buttons are the likely cause.
- An idle model that has not written yet shows "Usual speed 0 tok/s". The rule in `docs/DESIGN.md` is about models at work, so the lane does not judge it.

## On the measure itself

32. **P1 units.** The task says a P0 behaviour that fails is a FAIL. LAB-01 is P1, but its contract lists it under "What must hold". *Reading:* when only P1 units miss, the lane says MARGINAL. It is then not PASS, and gets a failure entry like any other.
33. **The rig is code every lane depends on.** `gym/lanes/dash_rig.py` and `gym/lanes/standin*.py` are the grader's, under the grader-owned `gym/lanes`. Please send a defect in them here instead of patching them.
34. **A first dry run is needed.** The lanes were proven on a Python stand-in, and G2 also on the original `launcher.py`. They have not seen the Rust programs. Please run `python3 gym/run.py dev <lane>` for each and send the `checks.jsonl` before any counted run.
