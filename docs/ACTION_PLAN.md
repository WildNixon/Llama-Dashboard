# Llama dashboard: action plan

> **This is history: why the Rust program was built, and what was known before it.** It was written on 2026-12-24 about the Python dashboard at commit `07cf46f`. "Today", "the launcher", and file and function names below mean that version. Nothing here is a promise or an open task. What the program does now is in [API.md](API.md), how it is built in [ARCHITECTURE.md](ARCHITECTURE.md), and what is done or left in [ROADMAP.md](ROADMAP.md).
>
> The dashboard serves many projects. Novel Foundry is the first and is used here for examples and measurements.

**Recommendation:** fix what the dashboard measures before adding any new charts. Today it loses calls, goes blind during long prompts and gives no sign of rejected requests. Any chart built on that data would be wrong. The fix is cheap: the server's log, which the launcher already captures, holds exact figures for every request.

## How this was checked

- Read all of `launcher.py`, `index.html`, the config files and the test suite's assertions.
- Ran the unmodified `launcher.py` on Linux against the real llama.cpp **b9524** (your version) and **b13681** (newest), using a small random-weight model on CPU. Only the Windows process calls were replaced.
- Read the b9524 source, and cloned the seven GitHub projects named in your notes.

**Not checked:** anything on your RTX 3080, your real models or Windows. The existing 19-check suite was not run, because it needs your PC. Items marked *(from code)* were read, not reproduced.

## 1. Problems found

### Wrong or missing data

| # | Problem | Evidence |
|---|---|---|
| H1 | **Calls are merged.** A finished call is inferred from counters read once a second, so calls that finish close together become one row. | 9 requests gave 3 rows. In another run, 5 quick calls gave 1 row. |
| H2 | **Rejected calls leave no trace in Recent calls.** A prompt larger than the context gets HTTP 400 and no row. | 9,000 tokens sent to an 8,192 context: 0 rows. The server log did record it. |
| H3 | **The dashboard goes blind during long prompts.** b9524 answers `/slots` only between prompt batches, the launcher gives up after 1.5 s, and the card then says "idle". | 6,000-token prompt: 8 of the 9 readings taken during prompt processing failed. A GPU is much faster than this CPU test, so expect it mainly on very long prompts or when a model has spilled off the card. |
| H4 | **Prompt processing is labelled "generating, 0 tok/s".** There is no separate state or progress figure. | Seen on both builds. |
| H5 | **"Last avg" is not the last call.** On b9524 it is the average since the model loaded. | After a 21.7 tok/s call it showed 38.6. |
| H6 | **Reused prompt tokens are not recorded.** | A repeated 6,000-token prompt was logged as 1 prompt token. |
| H7 | **Old data can look live** *(from code)*. The page checks that the launcher answers, not how old the snapshot is. | `refresh()` ignores `state.time`. |

### Risks for overnight Foundry runs

| # | Problem | Evidence |
|---|---|---|
| R1 | **Neither profile can do the whole-volume reads.** Those need 72,000–80,000 tokens. The graders have 32,768 and the writer 16,384. | `profiles.json`. By H2, these calls would be refused with nothing in Recent calls. |
| R2 | **Graders at 32,768 have not been measured.** E4B already pushed 1.2–3.0 GB off the card at 8,192. | Earlier measurements. |
| R3 | **"Ready" never tests a generation** *(from code)*. It checks status, context, slots and memory only. | `readiness()` |
| R4 | **Nothing recovers from a crash** *(from code)*. It is detected and shown, but there is no restart, alert or morning summary. | `_poll_once()` |
| R5 | **Stop waits behind a profile setup or settings reload** *(lock seen in test, limit from code)*. | The wait can last up to the 300 s load timeout per model. |
| R6 | **Shiro is only checked when a profile is set up** *(from code)*. If it starts later, only a manual Check notices. | `_apply_profile()` |
| R7 | **Each loaded model may use up to 8 GB of system RAM** for its prompt cache, by default. Two models could reach 16 GB. | Server log: `limits: 8192.000 MiB` |

### Upkeep

| # | Problem |
|---|---|
| U1 | Tests need your PC, the GPU and real models, so nothing can be checked before a change reaches you. |
| U2 | `calls.jsonl` and `logs\runs\` grow without limit. The server log is only rotated at server start. |
| U3 | Two `profiles.json.bak-*` files are committed, `test_data/` is not ignored, and the README is one line. |
| U4 | The page shows `models_max` from the config, not the value the active profile used. |

## 2. Your notes, checked

### Build these

| Idea | How it works here |
|---|---|
| Prompt vs. generation speed | Exact, per call, from the server log. |
| Prompt reuse | Can be derived from the log: tokens held at the end, minus new prompt tokens and output. |
| p50/p95 first-token time | Computed from logged calls. junkdog's p50/p95 figure is for `loom-serve`; it does not offer it for llama-server. |
| Roofline | Reduce it to one number: **percent of the memory-speed limit**. The limit is card bandwidth ÷ model size. Mag-Mell: about 912 GB/s ÷ 7.5 GB ≈ 120 tok/s, so your measured 78 is about 65%. A sharp fall is a good spill alarm. Both inputs are approximate, so confirm them on your PC. |
| Rule-based diagnosis | llama-doctor's rules are a good model (MIT licence, standard library only): slow prompt, slow output, near context limit, low reuse. |
| Demo data mode | From llama-metrics. It also solves U1. |
| Token uncertainty (entropy) | Works through `n_probs`, but the **caller** must ask for it. The dashboard cannot add it to Foundry's calls afterwards. |

### Change or drop these

| Idea | Why |
|---|---|
| M/G/1 queue model | It assumes random arrivals and one request at a time. Projects here send batches or single calls, so measure queue length and real waiting time instead of modelling them. |
| Batch size B* | Of no use to Foundry, which uses one slot. It matters for projects that send several requests at once, so build it as a **measured test** of 1, 2, 4 and 8 slots rather than a formula. |
| Fields `t_prompt_processing` and `t_token_generation` from `/slots` | They are not in the `/slots` output of b9524. Use the log. |
| Context-shift stability monitor | Context shift is **off by default**, and nothing in your config turns it on. The server refuses or stops instead. Show "truncated" and "near limit" warnings, and count shifts for any project that turns it on. |
| Hilbert-curve memory map | Cell layout is not exposed by the server. A bar showing reused / new / generated / free says more. |
| Attention heatmap and logit-lens path on live models | The server exposes neither attention nor hidden states. Fast attention, normally on, never produces the weights at all. It would take a custom C++ build and slow the model. Do this offline in the lab instead (Phase 6). |
| KL divergence, writer vs. grader | The two models use different vocabularies, so the comparison is not defined. It does work between two quantizations of the *same* model. |
| Interpretability projects | All three load a separate Hugging Face model, and Paul-HenryP's is GPT-2 only. They would not show what your GGUF models are doing. Candle can: see Phase 6. |

### Rust projects from your third note

| Project | Verdict |
|---|---|
| junkdog/llama-dashboard | Best reference for reading llama-server, and in Rust (MIT). We borrow its rules, not its screen: it is a terminal app with AMD-only card readings, and yours is NVIDIA. |
| Its formulas | Use the ones for reuse, draft acceptance and acceptance by position. **Do not use its context-fill formula**: its own later findings say it counts output twice. Tokens per decode call is not a true speed-up, because calls that check drafts cost more. |
| Candle | Use it for the lab. Active, and tested here. |
| philschmid/llama-candle-rs | A January 2024 example of using Candle 0.3. Go to Candle itself. |
| srush/llama2.rs | Good to read for the maths. Llama 2 only, needs its own file format and nightly Rust, and last changed in November 2023. |
| Ratatui, Plotters, egui_plot | Not needed. The page draws its charts in Rust as SVG, so they work in the browser and on a phone. |

**Caution on entropy:** low entropy means the model is sure of its wording, not that it is right. Use it to flag passages for review, not as a quality score.

## 3. The plan

Sizes: S = small change, M = one feature, L = several parts.

### Phase 0: before the next overnight run (on your PC)

| Step | Size | Done when |
|---|---|---|
| 0.1 Measure both profiles with the grader at 32,768, using a full-size call (6,000 in, 5,000 out) | S | Speed, card memory and spill are recorded for both |
| 0.2 Decide how whole-volume reads run (see section 4) | S | A profile can accept 80,000 tokens, or Foundry splits the volume |
| 0.3 Limit the prompt cache: `cache-ram = 2048` under `[*]` in `models.ini` | S | The server log shows the new limit |

Until Phase 2 is done, use `foundry-e2b` overnight. It is the only profile that has fitted on the card, though only at 8,192.

### Phase 1: make the numbers true

| Step | Fixes | Size | Done when |
|---|---|---|---|
| 1.1 Tests that run anywhere: a fake llama-server, plus Windows calls behind a small layer | U1 | M | Core tests pass on Linux with no GPU, and your 19 checks still pass on the PC |
| 1.2 Read finished calls from the server log. Match by model port and task number, and keep the counter method as a fallback | H1, H5, H6 | M | 9 requests, 3 of them parallel, give 9 correct rows |
| 1.3 Record rejected and failed calls, in red, with the reason | H2 | S | An over-long prompt appears within 2 s |
| 1.4 Separate states: *reading prompt* (with percent when known), *generating*, *idle*, *busy, not answering* | H3, H4 | M | A long prompt never shows as "idle" |
| 1.5 Show data age, and grey out the page after 5 s without an update | H7 | S | A paused poll loop is visible |
| 1.6 Clean the repo, write the README, limit log sizes | U2–U4 | S | No `.bak` files, and logs stay under a set size |

### Phase 2: safe overnight runs

| Step | Fixes | Size | Done when |
|---|---|---|---|
| 2.1 **Will it fit?** Run `llama-fit-params` before loading, and show the estimate in Settings and profiles | R2 | M | The estimate is within 10% of measured memory on 4 models |
| 2.2 Test generation as part of "ready", with a minimum speed per model | R3 | S | A model that loads but cannot generate is "not ready" |
| 2.3 Stop cancels a setup or reload in progress | R5 | M | Stop finishes within 5 s during a stuck load |
| 2.4 Overnight mode, **off by default**: restart after a crash and reload the profile, at most 3 times, then stop | R4 | M | Killing the server mid-run recovers; repeated crashes give up cleanly |
| 2.5 Watch for Shiro and memory spill during the run | R6 | S | Starting a watched server raises a warning by itself |
| 2.6 Morning report: calls, failures, restarts, slowest calls, speed over time | R4 | M | One page per run under `logs\runs\` |

2.4 needs your approval as a rule, because it lets the dashboard start the server without a button press.

### Phase 3: speed

Foundry's settings are the worked example. The same tests apply to any project.

Change one thing at a time and measure with the same calls.

| Step | Expected effect |
|---|---|
| 3.1 Writer context 16,384 → 12,288 (a full call needs about 11,000) | Frees about 640 MB |
| 3.2 Compress the writer's context memory: `cache-type-k = q8_0`, `cache-type-v = q8_0` | Frees about 1.2 GB. Compare the prose before keeping it |
| 3.3 Put fixed instructions first in Foundry prompts so they are reused | Less prompt time, visible once H6 is fixed |
| 3.4 Try `spec-type = ngram-mod`, which drafts from repeated text and needs no extra model | Could help graders that quote their input. Probably little for new prose |

3.1 and 3.2 together free about 1.5 GB, which is inside E4B's 1.2–3.0 GB spill. They may fix `foundry-e4b` or only reduce the problem. The figures assume Mag-Mell has the standard Mistral-Nemo layout; step 2.1 will confirm.

### Phase 4: history and diagnosis

| Step | Size |
|---|---|
| 4.1 Store calls and one-second samples in SQLite (part of Python, nothing to install) | M |
| 4.2 Charts: speed, first-token p50/p95, card memory, context use | M |
| 4.3 Percent of memory-speed limit, with a spill alarm | S |
| 4.4 Findings panel: plain-language problem, evidence, suggested fix | M |
| 4.5 Compare two runs side by side | M |
| 4.6 Probe button: one test prompt with `n_probs`, showing per-token uncertainty | M |

### Phase 5: newer llama.cpp

b13681 fixes H3 at the source: in the same test every `/slots` reading succeeded. It also adds a reused-token counter, load progress events and memory-based unloading.

- Install it in its **own folder**. Shiro uses the current one, so do not replace that.
- **It breaks one readout.** "Last avg" falls to 0 between calls because that figure now resets at every read. The existing activity test should fail for the same reason. Finish step 1.2 first.
- Done when all tests pass on both versions and output on fixed prompts has been compared.

### Phase 6: interpretability lab

A separate Rust program, `dash-lab`, that opens **your own GGUF files** and shows attention heatmaps, attention entropy and logit lens for a prompt you choose. It uses [Candle](https://github.com/huggingface/candle), so it needs no Python or PyTorch.

**Tested:** with a small patch, Candle's Llama code loaded a GGUF file, gave attention for every layer, and matched llama.cpp's top 5 predictions to about three decimal places. That was a random-weight, uncompressed test model on CPU, not one of yours.

| Your models | Expected support in Candle 0.11 *(from code, not tried)* |
|---|---|
| Qwen2.5 1.5B, Llama 3.1 8B, LFM2, Phi-4-mini | Has code for these model families |
| Mag-Mell 12B | Needs a fix: Candle works out the attention head size by a rule that Mistral-Nemo models do not follow |
| Gemma 4, Qwen3.5 | No GGUF version of the code found. Would need writing |

**Limits:** it replays a prompt, it does not watch live calls. It needs the card to itself, or runs slowly on CPU. A model's pictures are shown only after its predictions match llama.cpp.

## 4. Decisions for you

1. **Whole-volume reads.** I recommend a third profile, `foundry-volume`, with a grader alone at 81,920. The writer is unloaded, so the card has room. The catch is a reload when switching. The alternative is for Foundry to split volumes, which loses the whole-book view.
2. **Automatic restart overnight (2.4).** I recommend allowing it, limited to 3 tries.

## Order

[ROADMAP.md](ROADMAP.md) sets the order and replaces the phase order above. All phases, including 5 and 6, are in scope for 1.0.

## Sources

- llama.cpp [b9524](https://github.com/ggml-org/llama.cpp/tree/b9524) and [b13681](https://github.com/ggml-org/llama.cpp/tree/b13681)
- [junkdog/llama-dashboard findings](https://github.com/junkdog/llama-dashboard/blob/main/findings.md): measured llama-server quirks; its stalled-read finding matches H3
- [llama-doctor](https://github.com/msalsas/llama-doctor), [llama-metrics](https://github.com/crgregersen/llama-metrics), [zerollama-dashboard](https://github.com/jungrok5/zerollama-dashboard)
- [Candle](https://github.com/huggingface/candle), [llama2.rs](https://github.com/srush/llama2.rs), [llama-candle-rs](https://github.com/philschmid/llama-candle-rs), [egui_plot](https://github.com/emilk/egui_plot)
- [llm-attention-viz](https://github.com/Paul-HenryP/llm-attention-viz), [llm-attention-visualizer](https://github.com/sunnynguyen-ai/llm-attention-visualizer), [LLM-Interpretability-Dashboard](https://github.com/Albinator3000/LLM-Interpretability-Dashboard-w-Ollama-HF-PyTorch-LangChain-CBC-PENN-)
- [Arm: how decode uses memory](https://learn.arm.com/learning-paths/cross-platform/llm-decode-roofline/how-decode-uses-memory/) for the speed limit formula
- [Semantic entropy, Nature 2024](https://pmc.ncbi.nlm.nih.gov/articles/PMC11186750), [StreamingLLM](https://arxiv.org/pdf/2309.17453v3), [H2O](https://arxiv.org/pdf/2306.14048)
