# fake-llama-server

A stand-in for llama-server that needs no model and no graphics card. The tests and the gym's lanes use it. Real processes, real ports, real log lines; only the arithmetic is missing.

It takes the flags the dashboard passes to the real one and ignores the rest. With `--models-preset FILE` it is a router and starts **itself** again as a child process for each loaded model, on a free port, as llama-server does. With `-m FILE` it is a single-model server. The program is named `fake-llama-server`; the dashboard on Linux treats that and `llama-server` as llama-server. The Linux build of the dashboard exists for tests.

A model is any file at its section's path, even an empty one.

## Behaviour, from the environment or `FAKE_LLAMA_CONFIG`

`FAKE_LLAMA_CONFIG` names a JSON file read again on every request, so a test can change behaviour while it runs:

| Key | Default | Meaning |
|---|---|---|
| `build` | `"b9524"` | or `"b13681"`: the log shapes, `/slots`, `/metrics` and `/models` fields and habits of that build |
| `load_ms` | 200 | time to load |
| `prompt_tps`, `gen_tps` | 5000, 200 | speeds |
| `fail_load` | `[]` | model ids whose child exits with code 1 while loading |
| `hang_load` | `[]` | ids that stay on `loading` for ever, child alive |
| `die_load` | `[]` | ids whose child dies while the router keeps saying `loading` (a real b9524 fault) |
| `no_output` | `[]` | ids that load but answer every generation with HTTP 500 |
| `slow_start_ms` | 0 | before the router answers `/health` |
| `slots_block` | per build | b9524: `/slots` does not answer while a prompt is being read. b13681: it does |
| `fit_ms` | 0 | how long `llama-fit-params` takes |
| `late_port_ms` | 0 | how long a model's process runs before it opens its port |
| `draft_accept` | 0 | share of drafted tokens accepted; above 0 every call drafts, and the log has the real build's draft lines |
| `crash_after_calls` | 0 | the router process ends itself after this many finished calls, 0 for never |

Each of these can also be given as an environment variable `FAKE_LLAMA_<KEY>` in capitals, lists comma separated. The file wins.

## Requests

`/health`, `/models` (with `?reload=1`), `/models/load`, `/models/unload`, `/v1/models`, `/props`, `/slots`, `/metrics`, `/completion`, `/v1/completions`, `/v1/chat/completions`, streaming and not. Of a request's fields it uses `n_predict` or `max_tokens`, `n`, `n_probs`, `cache_prompt` and `stream`; the output never ends early, so `ignore_eos` changes nothing.

- Tokens: one per whitespace-separated word. A chat's template adds none.
- Output: words chosen from the prompt's hash, so the same prompt always gives the same text. `n_predict` or `max_tokens` words (default 16).
- Prompt reuse: with `cache_prompt` (default on), the longest common start with the slot's last content is not processed again; at least one token always is.
- A prompt of `n_ctx` tokens or more is HTTP 400 with llama-server's own message and log line, and no work.
- Output stops when the context is full, with `truncated = 1` in the log.
- A client that disconnects ends the generation; the log shows it as llama-server does.
- A busy server queues requests for a free slot.
- Every HTTP answer carries `X-Fake-Task: <task id>`, and `GET /fake/ledger` on the router returns every request handled as `[{model, task, status, prompt, reused, out, draft, draft_accepted, started, ended}]`: the truth to check a dashboard against. The ledger survives in `FAKE_LLAMA_LEDGER` (a file path, JSON lines) if that is set.

`llama-fit-params`: when run with `-fitp on`, or under the file name `llama-fit-params`, it prints an estimate in the real tool's format: model MiB = file size, context MiB = `c` / 32, compute = 100.

## What the page reads

- `GET /models` on b13681 has `memory` when the router got `--models-memory-margin` above 0: the real shape, on a made-up card `CUDA0` (model = file size, context = `c` / 32 MiB, compute = 100 MiB). `effective` is null until the model is loaded.
- `/metrics` has `n_tokens_max` and `n_busy_slots_per_decode` on both builds. b13681 also has `spec_decode_num_draft_tokens_total`, `spec_decode_num_accepted_tokens_total` and `spec_decode_num_drafts_total`.
- `/slots` `params` has `temperature`, `top_k`, `top_p`, `min_p` and `repeat_penalty`, from the request or the server's defaults.
