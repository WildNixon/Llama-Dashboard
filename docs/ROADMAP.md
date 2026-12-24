# Roadmap to 1.0

**Goal:** `llama-dash.exe`, one Rust program for Windows that any project on the PC can use to run local llama.cpp models, with every step of [ACTION_PLAN.md](ACTION_PLAN.md) done. Design: [ARCHITECTURE.md](ARCHITECTURE.md). Contract: [API.md](API.md).

**1.0 is reached when** every P0 row below is PASS. M1 to M8 and M10 can be proven without a graphics card. M9 can only be proven on the user's PC, so nothing before that may be called 1.0.

**Out of scope:** rewriting llama.cpp, running on more than one PC, and exposing the dashboard to the network.

## Stages

| Stage | Theme | Exit (requirement IDs) | Milestones | Now |
|---|---|---|---|---|
| **R0 Same as today** | The Rust program replaces the Python one | BASE-01–03, PORT-01–04 | M1, M2 | done |
| **R1 Trustworthy** | True numbers, many projects, safe overnight | DATA-01–05, PROJ-01–06, NIGHT-01–04 | M3, M4, M5 | done |
| **R2 Complete** | New page, diagnosis, speed, engines, lab | PAGE-01–04, DIAG-01–06, ENG-01–02, LAB-01 | M6, M7, M8 | done |
| **1.0 Proven** | Shown to work on the user's PC | every P0; DOC-01 | M10, M11, M9 | M10 done; M11 done; M9 waits for the user's PC |

## Milestones

**Lanes** (each milestone's gym lane): M1 G1, M2 G2, M3 G3, M4 G4, M5 G5, M6 G6, M7 G7, M8 G8, M10 G10, M9 G9. M11 has none: it only does its work on Windows, so the Windows run on GitHub decides (`crates/dash-setup/tests/on_windows.py`).

| Milestone | Theme | Closes | Why here |
|---|---|---|---|
| M1 | Foundations: workspace, fake llama-server, automatic checks, Windows build | BASE-01–03 | First: everything else needs it |
| M2 | Same as today, in Rust | PORT-01–04 | Needs M1 |
| M3 | True numbers: every call, honest states, stored | DATA-01–05 | Needs M2 |
| M4 | Projects, leases and fit | PROJ-01–06 | Needs M2 |
| M5 | Overnight: recovery, warnings, report | NIGHT-01–04 | Needs M3 and M4 |
| M6 | New page in Rust, with history | PAGE-01–04 | Needs M3 and M4 |
| M7 | Diagnosis and speed | DIAG-01–06 | Needs M3 and M4 |
| M8 | Several engines, and the lab | ENG-01–02, LAB-01 | Needs M3 |
| M10 | Clean up, optimize and prune, before the PC run | CLEAN-01–04 | After M5, M6, M7 and M8 |
| M11 | Installer and updater in the zip | SETUP-01–02 | After M10, before M9: the PC run starts with it |
| M9 | Proven on the user's PC | PC-01–07, DOC-01 | Last. After M10 |

## Requirements and where they stand

| ID | P | Status | Where | Note |
|---|---|---|---|---|
| BASE-01 | P0 | PASS | M1 | the whole test suite runs with no GPU and no Windows (lane G1) |
| BASE-02 | P0 | PASS | M1 | `fake-llama` behaves like b9524 and b13681 for what we read (lane G1) |
| BASE-03 | P0 | PASS | M1 | GitHub checks on Windows and Linux, with a ready `.exe` (lane G1) |
| PORT-01 | P0 | PASS | M2 | start, stop, adopt, load, unload, settings, rescan, watched servers (lane G2) |
| PORT-02 | P0 | PASS | M2 | the old page and every old API path work unchanged (lane G2) |
| PORT-03 | P0 | PASS | M2 | Stop finishes within 5 s during a stuck setup (lane G2) |
| PORT-04 | P0 | PASS | M2 | models outlive the dashboard, and are adopted when it returns (lane G2) |
| DATA-01 | P0 | PASS | M3 | 100 mixed calls give 100 correct rows, with reused tokens (lane G3) |
| DATA-02 | P0 | PASS | M3 | rejected and failed calls are shown with the reason, within 2 s (lane G3) |
| DATA-03 | P0 | PASS | M3 | reading, generating, idle and not answering are separate states (lane G3) |
| DATA-04 | P0 | PASS | M3 | calls made while the dashboard was closed are caught up, once each (lane G3) |
| DATA-05 | P0 | PASS | M3 | data age is shown; stored in SQLite; logs stay under a set size (lane G3) |
| PROJ-01 | P0 | PASS | M4 | a project is one TOML file; adding one needs no code (lane G4) |
| PROJ-02 | P0 | PASS | M4 | one project holds the card at a time, with a queue and expiry (lane G4) |
| PROJ-03 | P0 | PASS | M4 | a project not allowed to run unattended waits for the Allow button (lane G4) |
| PROJ-04 | P0 | PASS | M4 | the user's buttons outrank a project, after a confirm (lane G4) |
| PROJ-05 | P0 | PASS | M4 | fit estimate before loading, using `llama-fit-params` (lane G4) |
| PROJ-06 | P0 | PASS | M4 | "ready" includes a real test generation (lane G4) |
| NIGHT-01 | P0 | PASS | M5 | crash recovery: off unless turned on, at most 3 tries (lane G5) |
| NIGHT-02 | P0 | PASS | M5 | Windows is kept awake only while a run is active (lane G5) |
| NIGHT-03 | P0 | PASS | M5 | warnings for a watched server starting and for memory spill (lane G5) |
| NIGHT-04 | P0 | PASS | M5 | a report for each run and project (lane G5) |
| PAGE-01 | P0 | PASS | M6 | every old button works on the new page (lane G6) |
| PAGE-02 | P0 | PASS | M6 | usable at phone width and by keyboard (lane G6) |
| PAGE-03 | P0 | PASS | M6 | charts, percent of the speed limit, compare two runs (lane G6) |
| PAGE-04 | P0 | PASS | M6 | the user's redesign (pull request 1) is the design of the page, with its features (lane G6) |
| DIAG-01 | P0 | PASS | M7 | findings: problem, evidence, suggested fix (lane G7) |
| DIAG-02 | P0 | PASS | M7 | probe showing uncertainty word by word (lane G7) |
| DIAG-03 | P0 | PASS | M7 | speed test, one setting at a time, that can recommend "no change" (lane G7) |
| DIAG-04 | P0 | PASS | M7 | prompt reuse report for each project (lane G7) |
| DIAG-05 | P0 | PASS | M7 | gateway: exact project, roles, true first-token time (lane G7) |
| DIAG-06 | P1 | PASS | M7 | draft acceptance for projects that use drafting (lane G7) |
| ENG-01 | P0 | PASS | M8 | several llama.cpp builds side by side, chosen by project (lane G8) |
| ENG-02 | P0 | PASS | M8 | b9524 and b13681 both give correct numbers (lane G8) |
| LAB-01 | P1 | PASS | M8 | attention, entropy and logit lens from GGUF, checked against llama.cpp (lane G8) |
| CLEAN-01 | P0 | PASS | M10 | clean up: one way to do each thing, no dead code, clippy with no warnings, a review by someone who did not write it (lane G10) |
| CLEAN-02 | P0 | PASS | M10 | optimize: measured before and after for idle CPU, memory, page size, start time and history speed; a change that measures no better is taken out (lane G10) |
| CLEAN-03 | P0 | PASS | M10 | prune: unused files, dependencies, settings and docs gone; `launcher.py` and its tests stay until PC-01 passes (lane G10) |
| CLEAN-04 | P0 | PASS | M10 | nothing broke: G1 to G8 all pass again on the cleaned program (lane G10) |
| SETUP-01 | P0 | PASS | M11 | the zip has an installer: it puts the dashboard into the folder of the old one or a new one, as an app with shortcuts and an icon, and never overwrites settings, history or a changed project file |
| SETUP-02 | P0 | PASS | M11 | the installer also updates, goes back to the version before, and uninstalls; loaded models go on running, and nothing is changed when a file cannot be replaced |
| PC-01 | P0 | Planned | M9 | the 19 checks pass 10 times in a row on the user's PC |
| PC-02 | P0 | Planned | M9 | fit estimate within 10% on 4 real models |
| PC-03 | P0 | Planned | M9 | 3 nights of real projects with no lost call |
| PC-04 | P0 | Planned | M9 | works on a PC with no Python and no Rust |
| PC-05 | P1 | Planned | M9 | the lab matches llama.cpp on two real models |
| PC-06 | P1 | Planned | M9 | speed test run for two projects, and its advice accepted or refused |
| PC-07 | P0 | Planned | M9 | old settings and history carry over |
| DOC-01 | P0 | Planned | M9 | guides: setup, adding a project, API, troubleshooting |

## Decisions

| # | Decision | Where it stands | Owner | Needed before |
|---|---|---|---|---|
| D1 | Build all of it, through the Foundry | **Decided:** "use these and build till you hit 1.0" (2026-12-24) | the user | — |
| D2 | May the dashboard restart the server by itself after a crash (NIGHT-01) | **Decided:** yes. "yes to both, keep building till 1.0" (2026-12-24) | the user | M9 (PC-03) |
| D3 | A `foundry-volume` profile at 81,920 for whole-volume reads | **Decided:** yes. "yes to both, keep building till 1.0" (2026-12-24) | the user | M9 (PC-06) |

## Change log

- 2026-12-24: first version in this format, from the earlier 0.2 to 1.0 plan. M1 to M9 are its 0.2 to 1.0 in order, except that 0.7 (page) and 0.8 (diagnosis) no longer wait on each other. Nothing was cut.
- 2026-12-24: D2 and D3 answered yes. The founder's reading, not the user's words: `auto_restart = true` is set in the Novel Foundry project file, and a project that does not mention it still gets no restarts. `foundry-volume` is a normal profile that loads only when asked for. `allow_unattended` was not asked about and stays off.
- 2026-12-24: M10 added before the PC run, on the user's words: "Before pc run schedule a code clean up, optimize, and prune". It is numbered 10 but comes before M9, so no other number moves.
- 2026-12-24: PAGE-04 added on the user's words: "Pull request for new ui went through make sure its integrated with your work". The redesign becomes the design of the 1.0 page (`docs/DESIGN.md`).
- 2026-12-24: M1 to M8 reached: G1 to G8 each PASS on a counted run between efc6971 and 09e72c5 of this branch, graded by lanes of the independent grader. On a stand-in for llama-server and two real CPU builds; nothing here has run on a graphics card or on the user's PC. M10 starts.
- 2026-12-24: M10 reached: G1 to G8 counted again on the cleaned program (38ae83d), then G10, all PASS. One counted G1 run before that failed on a port two tests shared; it stays in the series. After it only what is made for Windows changed: the check of the finished program on GitHub, the folder to download, and a build without the Visual C++ runtime. That program is the release candidate. The steps on the user's PC: [first-run.md](guide/first-run.md).
- 2026-12-24: M11 added before the PC run, on the user's words: "lets build an installer/updater to package with the zip with it also installing these as an app and creating a short cut."
- 2026-12-24: M11 reached on GitHub's Windows machine (run 51626001702): installed over an old dashboard's folder, started from the shortcut, updated while it ran, taken back, uninstalled. Its settings and an edited project file stayed as they were. A review by someone who did not write it gave 12 findings; 11 led to changes in the program, and the second Windows warning is described in the guide. Not shown there: an update straight from GitHub with `gh`, and the user's own PC.
