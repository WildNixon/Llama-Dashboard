# API and behaviour contract

What `llama-dash` does, seen from outside. Shapes are in [`crates/dash-types/src/lib.rs`](../crates/dash-types/src/lib.rs); this file says what they mean. Where this file is silent about an old path, `launcher.py` is the reference.

## Running it

```
llama-dash [--dir DIR] [--open]
llama-dash --version
llama-dash import [--dir DIR]     # profiles.json to projects/*.toml, see below
```

`DIR` (default: the folder of the `.exe`) holds `config.json`, `models.ini`, `profiles.json`, `projects/*.toml`, `dash.db` and `logs/`. If a dashboard already runs on the port, print "already running" and exit 0. If another program holds the port, exit 2. It never starts llama-server by itself at launch.

`config.json` keeps every old key. New keys, all optional:

| Key | Default | Meaning |
|---|---|---|
| `engines` | `{}` | `{"b13681": "D:\\...\\llama-server.exe"}`. `server_exe` is always the engine `default` |
| `fit_exe` | beside the engine | path of `llama-fit-params` |
| `watch_groups` | from `watch_ports` | `{"shiro": {"ports": [8090], "names": {"8090": "phi"}}}`. Old `watch_ports` without groups form the group `watched` |
| `bandwidth_gbs` | from the driver | memory speed for the speed limit |
| `fit_margin_mib` | 600 | card memory to keep free |
| `log_max_mb` | 50 | the server log is rotated above this at the next server start, one old file kept |
| `keep_days` | 90 | calls, samples and run records older than this are deleted |

## Rules for every request

- Listens on 127.0.0.1 only. `Host` must be `127.0.0.1:<port>` or `localhost:<port>`, otherwise 403. This covers `/gw/` too.
- Every POST under `/api/` needs `X-Llama-Dash: 1`, and an `Origin`, if sent, must be the dashboard's own. Otherwise 403.
- Gateway paths do not need the header, but a request with a foreign `Origin` is 403.
- A body that is not a JSON object is 400. Unknown path is 404. Errors are `{"ok": false, "error": "..."}`. Actions that fail answer 200 with `ok: false`, as before, except where a status is named here.

## Old paths, unchanged

`GET /`, `/api/state`, `/api/profiles`, `/api/profile/ready[?name=]`, `/api/calls[?n=]`, `/api/ping`. `POST /api/server/start`, `/api/server/stop`, `/api/models/load`, `/unload`, `/unload-all`, `/settings`, `/rescan`, `/api/profile/apply`, `/api/watched/stop`. Fields may be added, never removed or renamed. `/api/ping` still answers `{"ok": true, "app": "llama-dashboard"}`, plus `version`.

`GET /` is the new page, with its files served from the program under `Content-Security-Policy: default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; img-src 'self'; connect-src 'self'`. `GET /classic` is the old `index.html`, unchanged.

Differences on purpose:

1. Stop cancels whatever start, setup, reload, test or speed test is running, and finishes within 5 s. The cancelled request answers `ok: false` with an error saying it was stopped. Stop means that the user wants the card free: every lease that waits then needs an Allow (`needs_allow`), also of a project with `allow_unattended`, so nothing starts by itself. An Allow lets that one lease through and the others go on waiting for theirs; Start ends it for all. A lease asked for after the Stop follows the usual rules.
2. `stats.tps_avg` is the last finished call's speed.
3. A failed reading keeps the last values and sets `activity: "not_answering"`.
4. `/api/profile/apply` also runs a short test generation on each model. No output, or slower than `min_tps`, is "not ready". Readiness itself never generates; it reports the last test. `Readiness.project`, `profile.active_project` and `profile.applying_project` say whose profile it is, since two projects may use one name.
5. A profile name may be written `project/profile`. A bare name works when only one project has it; otherwise the error lists the choices. This holds for every path that takes a profile, `/api/profile/ready?name=` too.

## Calls

`GET /api/calls?n=&project=&model=&status=&run=&before=`: newest `n` (default 200, most 5000), oldest first. `before` is a call id, for paging.

- Calls come from the llama-server log. **Every request that reached a model gives exactly one row**, also when several run at once, and also when it ended while the dashboard was closed (`caught_up`). Restarting the dashboard never repeats a row.
- `tokens_known`: false when a cancelled or failed call's token counts could not be read from the log. Its three counts are then 0 and mean nothing: show "not known", and leave the row out of every sum, average and speed, and of every finding but `rejected_calls`, which counts calls, not tokens. A call whose client left while it still waited for a slot used none, so its 0 is known. `RunSummary.unknown_tokens` counts such rows of a run. A missing field reads as true.
- `reused_tokens` = tokens held at the end + 1 − new prompt tokens − output tokens, never below 0.
- Times of caught-up calls are worked out from the log's own clock.
- A refused prompt is a row with `status: "rejected"` and the reason, within 2 s.
- If the log cannot be read or its format is unknown, calls come from counters (`source: "counter"`), `calls_exact` is false and a notice says so.
- `project`, `profile` and `run_id` are those in force when the call ended. Gateway calls carry the gateway's project, and are still one row, not two.

## Projects

`projects/<id>.toml`:

```toml
name = "Novel Foundry"
engine = "default"
auto_restart = false
allow_unattended = false
blocked_by = ["shiro"]       # watch groups

[profile.foundry-e2b]
description = "..."
load_timeout_s = 300
flags = { cache-ram = 2048 } # added to the preset's [*] section
models = [
  { role = "writer", id = "MN-12B-Mag-Mell-R1-Q4_K_M", ctx = 16384, slots = 1, min_tps = 20 },
  { role = "grader", id = "gemma-4-E2B-it-Q4_K_M", ctx = 32768, slots = 1, flags = { cache-type-k = "q8_0" } },
]
```

- `ctx` is per slot. A bare `slots`-less model leaves the slot count to llama.cpp.
- Files are read again when they change; no restart. A broken file shows as a project with `error` and disturbs nothing else.
- `profiles.json` is still read, as project `default`. A TOML profile of the same name hides the `default` one when a bare name is used. In `profiles.json`, `refuse_if_shiro_running: true` means "blocked by every watched port".
- `import` (also `POST /api/projects/import`) writes each `profiles.json` profile into `projects/imported.toml`, leaves the original alone and never overwrites a file.
- Editing a model's context or slots on the page also updates the active profile's file, keeping its comments.

`GET /api/projects` → `{ok, projects: [Project]}`.

## Editing profiles

| Path | Body | Answer |
|---|---|---|
| `POST /api/profile/add` | `{name, from?, description?}` | `{ok, name: "project/profile"}`. With `from`, a copy of that profile in the same file. Without it, the models loaded now with their context and slots, in `profiles.json` |
| `POST /api/profile/rename` | `{name, to}` | `{ok, name}`. A profile that is set up stays set up |
| `POST /api/profile/delete` | `{name}` | `{ok}`. A running server and its models are left as they are |

A new name is 1 to 40 letters, numbers, spaces, `-`, `_` or `.`, and no other profile of the same file has it, whatever the case. Rename and delete are refused while a lease that a program asked for holds or waits for the profile. All three are refused while a profile is being set up or a speed test runs. A file that cannot be read is not rewritten. In a project's file, comments and the other profiles stay as they were; deleting a profile takes the comments on its own header with it.

## Leases

One holder at a time.

| Path | Body | Answer |
|---|---|---|
| `POST /api/lease` | `{project, profile, ttl_s?=600, wait?=true, name?}` | `{ok, lease: Lease}`. Returns at once; poll or listen for `active` |
| `GET /api/lease?id=` | | `{ok, lease}`; 404 for an unknown id |
| `POST /api/lease/renew` | `{id}` | `{ok, lease}`; `ok: false` when it is over |
| `POST /api/lease/release` | `{id}` | `{ok}`. Ends the run. Models stay loaded until someone needs the card |
| `POST /api/lease/allow` | `{id}` | the user's Allow, for this one lease |
| `POST /api/lease/deny` | `{id}` | `refused`. Works on any lease that is still waiting: `queued` or `needs_allow` |

- States: `queued → needs_allow → preparing → active → released | expired | failed`, or `refused`. `needs_allow` is skipped when the project has `allow_unattended = true`.
- Expiry: no renew and no call by the holder for `ttl_s`. A call in progress keeps it alive, through the gateway or straight to a model, however long it takes, until it has made no progress for 900 s: no bytes of the answer, and no change in the task or token counts of its slot. `ttl_s` is at most 86400; more is an error.
- `wait: false` with the card taken gives `refused`, and `message` names the holder.
- A project asking again for the profile it holds gets the same lease. Another project asking for the same engine and identical profile settings still waits: sharing is not in 1.0.
- `blocked_by` groups that are up give `refused`, naming the ports.
- If the fit estimate says `spills`, the lease goes on but carries the warning in `message`.
- First come, first served. A lease that waits for Allow does not block those behind it.
- `POST /api/profile/apply` makes an `implicit` lease (ttl 600 s) for the profile's project. A second apply by the same project replaces it. Its implicit lease ending changes nothing on the server.
- A page action that would disturb a lease held by a project (`server/stop`, `server/start` with a different setup, `models/load`, `unload`, `unload-all`, `settings` of a model in use, `profile/apply` for another project, `bench/start`) answers **409** `{ok: false, needs_confirm: true, error}` naming the project, unless the body confirms it. The answer has `holder`, the id of the lease it named. `"confirm": "<that id>"` agrees to end that lease only: if another one holds the card by then, the answer is a new 409 that names it. The page always sends the id. `"confirm": true` agrees whoever holds the card, for scripts. An action that waited in the queue looks again when its turn comes, and may answer 409 then. Implicit leases ask only for `profile/apply` by another project, `lease` and `bench/start`; the old buttons behave as before. A confirmed action that takes the card ends the lease as `failed`, with the reason.

## Runs

A lease or an applied profile opens a run; its end closes it. `GET /api/runs?project=&n=` → `{ok, runs: [Run]}`, newest first, `GET /api/runs/{id}` → `{ok, run}`, `GET /api/runs/{id}/report` → a self-contained HTML page, also written to `logs/runs/` when the run ends. `GET /api/runs/compare?a=&b=` → `Compare`. The old JSON run record is still written by `profile/apply`.

A run left open by a crash of the dashboard is continued if the server and lease are still there, otherwise closed as `abandoned`.

## Overnight

- `auto_restart` applies only while that project's lease is active. An implicit lease counts, so a profile set up through the old `/api/profile/apply` recovers too when its project file turns this on. After a crash: restart, reload the same profile, test, at most 3 times in a run, waiting 2, 10 and 30 s. Then the lease is `failed` and the server stays stopped. Pressing Stop never triggers it.
- The PC is kept awake from `preparing` to the end of a lease, not otherwise. The screen may sleep.
- A watched server that starts during a run, card memory spill above 300 MiB, and each restart become run events and notices.

## Live updates

`GET /api/events` is a server-sent event stream. Event `state` carries `State`: one at once, then after each reading (about 1 s) and right after each action.

## Readings

- `reading`: a slot is busy and has produced nothing. `prompt_progress` is given when the build reports it.
- `generating`: a slot is busy and has output.
- `not_answering`: the process is alive and the last reading failed or timed out.
- `idle`: only after a good reading that shows no busy slot.

## Findings

Rules look at the last 15 minutes and the current state. Keys: `spill`, `slow_output`, `slow_prompt`, `near_context` (over 90%), `rejected_calls`, `truncated`, `low_reuse`, `speed_limit_drop`, `not_answering`, `low_vram`, `watched_sharing`, `cache_ram` (prompt caches could exceed half of system memory). No data means no finding.

When three of them speak ("good" is a call that ended well, with known counts):

- `slow_output`: the middle speed of the latest 5 good calls (at least 3) of 20 or more output tokens, not overlapping others, is under half the usual. The usual is the higher of the model's own median and the median of the earlier calls in the window.
- `slow_prompt`: the latest 5 good calls (at least 3) with 500 or more new prompt tokens are read at under 200 tokens per second and take 5 s or more; or at under half the speed of at least 3 earlier ones and take 1 s or more. A slower prompt that still takes under a second is not worth a warning.
- `low_reuse`: at least 10 good calls that average 500 or more prompt tokens, with under 10 percent reused.

`GET /api/reuse?project=&days=7` → `{ok, models: [{model, calls, prompt_tokens, reused_tokens, reuse_pct, advice}]}`.

## History

`GET /api/history?metric=&from=&to=&model=&run=&points=300`. Metrics: `tps`, `prompt_tps`, `ttft_p50`, `ttft_p95`, `vram`, `spill`, `gpu_util`, `gpu_temp`, `ctx_used`, `calls`, `speed_limit_pct`. Empty buckets are `null`, never 0.


### The last 15 minutes, live

`GET /api/history` without `metric` → `{ok, now, seconds: 900, models: {<id>: {t: [], tps: [], queued: [], slots: [[]]}}}`, one entry per reading of each loaded model, oldest first. `slots` has one list per slot: 0 idle, 1 reading, 2 writing. Kept in memory only.

Beside the older fields, with these exact names (the redesigned page reads them):

- `State.events`: `[["HH:MM:SS", message]]`, the last 60 things the dashboard did, oldest first.
- `Model.memory`: from `memory` in the router's `GET /models`, on builds that have it: `{status, loaded_mib, fixed_mib, mib_per_token}`, else null. b13681 gives it only when the router runs with `--models-memory-margin` above 0, which also makes the router unload models by itself; the dashboard does not set that, so this is normally null and the fit comes from `POST /api/fit`.
- `Stats`: `waits` `{count, longest, now}` (queueing for a slot in the last 5 minutes, seconds; `now` is null when nobody waits; `count` is how many times a queue formed, not how many requests stood in it), `ctx_peak`, `busy_per_decode`, `drafted`, `draft_accepted` (from our own call rows on builds without those metrics).
- `Slot`: `phase` (`idle`, `reading`, `writing`), `cached` (prompt tokens reused by the call in the slot), `params` (`temperature`, `top_k`, `top_p`, `min_p`, `repeat_penalty`, `n_predict` while busy, else null).
- `Call.cached_tokens`: the same as `reused_tokens`; null when `tokens_known` is false, or when the row comes from the server's counters (`source` `counter`).

## Fit

`POST /api/fit` with `{model, ctx?, slots?, flags?}` or `{profile}`. Uses `llama-fit-params`, which loads nothing onto the card. `other_used_mib` is card memory used by programs that are not our models. `fits`: at least the margin is left. `tight`: less than the margin is left. `spills`: does not fit.

One estimate runs at a time. A request that still waits is replaced by a newer one for the same model or profile, and then answers `{ok: false, error: "A newer estimate was asked for, so this one was left out."}`. Repeated questions are answered from memory while the model file is unchanged.

## Probe

`POST /api/probe` `{model, prompt, n_predict?=64, top?=10}`. The model must be loaded; never loads one. Greedy. `entropy` is in bits over the returned candidates, renormalised.

## Speed test

`POST /api/bench/start` `{project, profile, model, tests?: [{setting, value}], prompt?, n_predict?=200, repeats?=3}`, `GET /api/bench`, `POST /api/bench/cancel`. `setting` is `ctx`, `slots`, `cache-type` or a flag for speed or memory; a flag that names a file or an address is an error. When a change is recommended, `Bench.keep` is the exact text to paste into the project's file, valid TOML with real llama-server flags (`cache-type-k` and `cache-type-v`, never `cache-type`), and `Bench.keep_where` says where it goes. For a profile of `profiles.json`, `keep` is JSON, because that file is JSON.

- Measures the profile as it is, then each change **alone**, then puts the original setup back, also after a cancel or failure.
- Default tests: context at 75%, `cache-type-k` and `v` at `q8_0` together, `spec-type = ngram-mod`, and 2 slots.
- Uses fixed prompts, greedy, prompt cache off. First sample of each is thrown away.
- Recommends a change only if its lowest sample beats the baseline's highest **and** speed is at least 5% better, or it removes a spill without costing more than 5% speed. Otherwise the advice is to keep the current settings.
- Never writes a setting.

## Gateway

`/gw/<project>/v1/*` forwards to llama-server and streams the answer through unchanged.

- `model` may be a role of the project's active profile (`"writer"`) or a model id.
- 409 when the project does not hold the lease. 404 for an unknown project. 502 when llama-server does not answer.
- Records exact project and first-token time. A client that disconnects cancels the call.
- It never retries: a retry could write the same scene twice.

## Unknown keys in a project file

A key that means nothing is never ignored in silence: the project still works, and its `error` stays null, but `warnings: [String]` names the key, the line and, where it can, what was probably meant. This covers `projects/*.toml`, not `profiles.json`. A value that cannot be used is named too.
