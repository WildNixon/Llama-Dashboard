// A stand-in for llama-dash: serves dist/ under the strict policy and keeps just enough state for actions to have
// an effect. Run it alone to look at the page:  node tests/mock.mjs 8781   then open http://127.0.0.1:8781/
// POST /mock changes how it behaves: {scene, delay, fail, frozen, stream, patch, fits, ahead}. GET /mock lists the POSTs it got.
import http from "node:http";
import { readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import path from "node:path";

const DIST = path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "dist");
const TYPES = { ".html": "text/html; charset=utf-8", ".js": "text/javascript", ".css": "text/css", ".svg": "image/svg+xml", ".wasm": "application/wasm" };
export const CSP = "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; img-src 'self'; connect-src 'self'";
const now = () => Date.now() / 1000;
const local = ts => { const d = new Date(ts * 1000); return new Date(d - d.getTimezoneOffset() * 60000).toISOString().slice(0, 19); };

const WRITER = "MN-12B-Mag-Mell-R1-Q4_K_M", GRADER = "gemma-4-E2B-it-Q4_K_M", SMALL = "Phi-4-mini-instruct-Q5_K_M";

function empty() {
  return {
    ok: true, ready: true, time: now(), version: "0.9.0",
    server: { phase: "stopped", pid: null, port: 8080, responsive: null, uptime: null, message: "", models_max: 2, exe: "llama-server.exe",
      url: "http://127.0.0.1:8080", children: 0, engine: "default", build: null, step: "", restarts: 0 },
    models: [], gpu: null, watched: [], log: [], profile: { names: [], active: null, active_project: null, applying: null, applying_project: null, check: null }, calls: [],
    defaults: { ctx: null, slots: null }, projects: [], lease: { holder: null, queue: [] }, run: null, findings: [], bench: null,
    calls_exact: true, notices: [], events: [],
  };
}

function call(id, over) {
  const ts = now() - (400 - id) * 40;
  return { time: local(ts), ts, model: id % 3 ? WRITER : GRADER, profile: "foundry-e2b", prompt_tokens: 5000 + id * 7, prompt_s: 4.2, out_tokens: 900 + id,
    gen_s: 38.5, total_s: 42.7, gen_tps: 23.4, id, project: "novel-foundry", run_id: 14, engine: "default", task: id * 10, status: "ok", reason: null,
    reused_tokens: 1200, n_ctx: 16384, ttft_ms: 4210, ttft_exact: false, draft_tokens: null, draft_accepted: null, source: "log", caught_up: false, tokens_known: true,
    cached_tokens: over?.tokens_known === false ? null : over?.reused_tokens ?? 1200, ...over };
}
const slot = (id, over) => ({ id, busy: false, task: null, n_ctx: 16384, ctx_used: 0, decoded: 0, remaining: null, tps: 0, activity: "idle", prompt_total: 0, prompt_done: 0, prompt_progress: null,
  phase: { reading: "reading", generating: "writing" }[over?.activity] ?? "idle", cached: 0, params: over?.busy ? { temperature: 0.8, top_k: 40, top_p: 0.95, min_p: 0.05, repeat_penalty: 1, n_predict: -1 } : null, ...over });
const stats = (slots, over) => ({ slots, slots_ok: true, tps_live: 0, busy: slots.filter(s => s.busy).length, tps_avg: 0, prompt_tps_avg: 0, tokens_out: 0, tokens_in: 0, deferred: 0, read_at: now(), waits: { count: 0, longest: 0, now: null }, ctx_peak: 0, busy_per_decode: 0, drafted: 0, draft_accepted: 0, ...over });
const model = (id, over) => ({ id, path: `D:\\models\\${id}.gguf`, size: 7_477_208_192, status: "unloaded", exit_code: null, missing: false, ctx: 16384, slots_conf: 1,
  vision: false, port: null, stats: null, activity: null, load_progress: null, pid: null, vram_dedicated_mib: null, vram_shared_mib: null, speed: null, memory: null, ...over });
const lease = (id, project, profile, status, over) => ({ id, project, profile, status, since: now() - 340, expires: null, ttl_s: 600, implicit: false, message: "", run_id: null, place: null, ...over });
const summary = over => ({ calls: 412, ok: 409, rejected: 2, errors: 0, cancelled: 0, truncated: 1, restarts: 0, unknown_tokens: 0, prompt_tokens: 2_100_000, reused_tokens: 410_000,
  out_tokens: 390_000, tps_p50: 23.1, ttft_p50_ms: 4100, ttft_p95_ms: 9800, vram_peak_mib: 9900, spill_peak_mib: 0, by_model: [], warnings: [], slowest: [], ...over });
const run = (id, over) => ({ id, project: "novel-foundry", profile: "foundry-e2b", name: "", status: "finished", started: now() - (15 - id) * 86400, ended: now() - (15 - id) * 86400 + 30000,
  engine: "default", settings: {}, summary: summary(), ...over });

function rich() {
  const s = empty();
  Object.assign(s.server, { phase: "running", pid: 4312, responsive: true, uptime: 15420, children: 2, build: "b9524" });
  s.defaults = { ctx: 8192, slots: null };
  s.gpu = [{ name: "NVIDIA GeForce RTX 3080", used_mib: 9420, total_mib: 10240, util: 97, temp: 71, bandwidth_gbs: 760 }];
  s.models = [
    model(GRADER, { status: "loaded", size: 3_220_000_000, ctx: 32768, activity: "reading", pid: 5012, vram_dedicated_mib: 1615, vram_shared_mib: 0,
      stats: stats([slot(0, { busy: true, activity: "reading", n_ctx: 32768, ctx_used: 5200, cached: 1200, task: 7071, prompt_total: 12000, prompt_done: 5160, prompt_progress: 0.43 })], { tps_avg: 51.2, tokens_in: 812345, tokens_out: 99120, waits: { count: 3, longest: 41, now: null }, ctx_peak: 14100 }) }),
    model(WRITER, { status: "loaded", activity: "generating", pid: 5011, vram_dedicated_mib: 7105, vram_shared_mib: 312, speed: { limit_tps: 56.2, last_tps: 23.1, percent: 41.1 },
      stats: stats([slot(0, { busy: true, activity: "generating", ctx_used: 11840, cached: 1200, task: 7070, decoded: 1204, remaining: 3796, tps: 23.4 })], { tps_live: 23.4, tps_avg: 23.1, tokens_in: 1310222, tokens_out: 291004, deferred: 1, waits: { count: 0, longest: 0, now: 12 }, ctx_peak: 14912, drafted: 4000, draft_accepted: 2600, busy_per_decode: 1 }) }),
    model(SMALL, { size: 2_800_000_000, slots_conf: null, ctx: 8192, vision: true }),
    model("Qwen2.5-1.5B-Instruct-Q8_0", { missing: true, size: null }),
    model("LFM2-8B-A1B-Q4_K_M", { status: "failed", exit_code: 1 }),
  ];
  s.watched = [
    { port: 8090, name: "phi", up: true, llama: true, model: "phi-4-mini", pid: 77, note: "", group: "shiro", stats: stats([slot(0), slot(1)], { tps_avg: 61.7 }) },
    { port: 8091, name: "router", up: false, llama: false, model: null, pid: null, note: "", group: "shiro", stats: null },
    { port: 8092, name: "", up: true, llama: false, model: null, pid: 90, note: "in use by python.exe", group: "shiro", stats: null },
  ];
  s.events = [["04:10:01", "Started llama-server (process 4312)."], ["04:10:20", `Loaded ${WRITER}.`], ["04:11:02", `Loaded ${GRADER}.`]];
  s.log = Array.from({ length: 60 }, (_, i) => `[50${i}] slot update_slots: id  0 | task ${i} | prompt processing progress, n_tokens = ${i * 128}, progress = 0.${i}`)
    .concat("srv  load_model: loading model 'gemma-4-E2B-it-Q4_K_M.gguf'", "srv  update: no free slot, task 71 is deferred", "ggml_cuda: out of memory", "srv  log_server_r: request: POST /v1/chat/completions 127.0.0.1 200");
  const names = [["default", "foundry-e4b"], ["novel-foundry", "foundry-e2b"], ["novel-foundry", "foundry-volume"], ["chat", "helper"]];
  s.profile.names = names.map(([project, name]) => ({ name, description: `The ${name} set-up, for ${project}.`, models: [WRITER, GRADER], project }));
  Object.assign(s.profile, { active: "foundry-e2b", active_project: "novel-foundry" });
  const pm = (id, role, ctx, slots, over) => ({ id, role, ctx, slots, flags: {}, min_tps: null, ...over });
  const prof = (name, models) => ({ name, description: `The ${name} set-up.`, models, load_timeout_s: 300, models_max: null, flags: { "cache-ram": "2048" } });
  const proj = (id, name, profiles, over) => ({ id, name, engine: "default", auto_restart: false, allow_unattended: false, blocked_by: ["shiro"], profiles, error: null, warnings: [], ...over });
  s.projects = [
    proj("default", "", [prof("foundry-e4b", [pm(WRITER, "writer", 8192, 1)])]),
    proj("novel-foundry", "Novel Foundry", [prof("foundry-e2b", [pm(WRITER, "writer", 16384, 1, { min_tps: 20 }), pm(GRADER, "grader", 32768, 1, { flags: { "cache-type-k": "q8_0" } })]),
      prof("foundry-volume", [pm(GRADER, "grader", 81920, 1)])], { auto_restart: true, allow_unattended: true }),
    proj("chat", "Chat helper", [prof("helper", [pm(SMALL, "chat", 8192, null)])]),
    proj("broken", "", [], { error: "projects/broken.toml, line 3: expected `=`, found `:`." }),
  ];
  s.run = run(14, { status: "active", ended: null, started: now() - 7800 });
  s.lease.holder = lease("L1", "novel-foundry", "foundry-e2b", "active", { since: now() - 7800, expires: now() + 540, run_id: 14 });
  s.lease.queue = [lease("L2", "chat", "helper", "needs_allow", { place: 1 }), lease("L3", "default", "foundry-e4b", "queued", { place: 2 })];
  s.calls = Array.from({ length: 15 }, (_, i) => call(386 + i, i === 12 ? { status: "rejected", reason: "The prompt is larger than the context: 18,220 tokens asked, 16,384 available (exceed_context_size_error).", out_tokens: 0, gen_s: 0, gen_tps: null, ttft_ms: null }
    : i === 10 ? { status: "truncated", reason: "The context was full." } : i === 7 ? { status: "cancelled", reason: "the client went away", tokens_known: false, prompt_tokens: 0, reused_tokens: 0, out_tokens: 0, gen_tps: null, prompt_s: 0, gen_s: 0, total_s: 0, ttft_ms: null, n_ctx: null }
    : i === 6 ? { status: "cancelled", prompt_tokens: 0, reused_tokens: 0, out_tokens: 0, gen_tps: null } : i === 5 ? { caught_up: true } : {}));
  s.findings = [
    { id: "spill", severity: "problem", model: WRITER, project: "novel-foundry", title: "Part of the model is in system memory", evidence: "312 MiB spilled; output fell from 38 to 23 tok/s.", suggestion: "lower the context to 12,288, or compress the context memory (cache-type-k = q8_0)." },
    { id: "low_reuse", severity: "info", model: GRADER, project: null, title: "Little prompt text is reused", evidence: "4% of 812,345 prompt tokens in the last 15 minutes.", suggestion: "put the fixed instructions first." },
  ];
  s.notices = ["The server log was rotated at 02:10."];
  return s;
}

export function start(port = 0) {
  let fitted = {}, state, scene, delay = 0, fail = null, frozen = false, stream = true, posts = [], ahead = 0;
  const clients = new Set();
  const reset = name => { scene = name; state = name === "empty" ? empty() : rich(); delay = 0; fail = null; frozen = false; stream = true; posts = []; fitted = {}; ahead = 0; };
  reset("rich");
  const find = id => state.models.find(m => m.id === id);
  const tick = () => {
    if (frozen) return;
    state.time = now() + ahead;
    for (const m of state.models) if (m.stats && m.activity !== "not_answering") m.stats.read_at = state.time;
    if (state.server.uptime != null) state.server.uptime++;
    const w = find(WRITER)?.stats?.slots[0];
    if (w?.busy) { w.decoded += 23; w.ctx_used += 23; }
  };
  const push = () => { if (stream) for (const c of clients) c.write(`event: state\ndata: ${JSON.stringify(state)}\n\n`); };
  const timer = setInterval(() => { tick(); push(); }, 1000);

  const load = m => Object.assign(m, { status: "loaded", activity: "idle", stats: stats([slot(0)]) });
  const unload = m => Object.assign(m, { status: "unloaded", activity: null, stats: null });
  // Actions that would disturb the project holding the card.
  const disturbs = ["/api/server/stop", "/api/models/load", "/api/models/unload", "/api/models/unload-all", "/api/bench/start", "/api/profile/apply"];
  const actions = {
    "/api/server/start"() { Object.assign(state.server, { phase: "running", pid: 1, uptime: 0, responsive: true }); return { ok: true, already: false, pid: 1 }; },
    "/api/server/stop"() { Object.assign(state.server, { phase: "stopped", pid: null, uptime: null }); state.models.forEach(m => m.status === "loaded" && unload(m)); state.lease.holder = null; return { ok: true, already: false }; },
    "/api/models/load"({ model: id }) { const m = find(id); if (m.status === "failed") return { ok: false, error: `${id} did not load: not enough memory on the card.`, log: ["ggml_cuda: out of memory", "exiting"] }; load(m); return { ok: true }; },
    "/api/models/unload"({ model: id }) { unload(find(id)); return { ok: true }; },
    "/api/models/unload-all"() { const on = state.models.filter(m => m.status === "loaded"); on.forEach(unload); return { ok: true, count: on.length }; },
    "/api/models/rescan"() { state.models.push(model("new-model-Q4", {})); return { ok: true, added: ["new-model-Q4"], note: "" }; },
    "/api/models/settings"({ model: id, ctx, slots }) {
      const n = slots === "auto" ? null : slots;
      if (id === "*") state.defaults = { ctx, slots: n }; else Object.assign(find(id), { ctx, slots_conf: n });
      return { ok: true, applied: true, reloaded: find(id)?.status === "loaded" ? [id] : [], note: "" };
    },
    "/api/profile/apply"({ name }) {
      const [project, profile] = name.split("/");
      Object.assign(state.profile, { active: profile, active_project: project });
      state.lease.holder = lease("L9", project, profile, "active", { implicit: true });
      return { ok: true, restarted: true, record_file: "logs/runs/x.json", record: { profile, project, ready: true }, lease: state.lease.holder.id };
    },
    "/api/watched/stop"({ port: p }) { Object.assign(state.watched.find(w => w.port === p), { up: false, stats: null }); return { ok: true, already: false }; },
    "/api/lease/allow"({ id }) { const i = state.lease.queue.findIndex(l => l.id === id); const [l] = state.lease.queue.splice(i, 1); l.status = "queued"; state.lease.queue.unshift(l); return { ok: true, lease: l }; },
    "/api/lease/deny"({ id }) { const l = state.lease.queue.find(l => l.id === id); state.lease.queue = state.lease.queue.filter(o => o !== l); return { ok: true, lease: { ...l, status: "refused" } }; },
    "/api/lease/release"() { const l = state.lease.holder; state.lease.holder = null; return { ok: true, lease: { ...l, status: "released" } }; },
    "/api/profile/add"({ name, from, description }) {
      if (state.profile.names.some(p => p.name === name)) return { ok: false, error: `There is already a profile named '${name}'.` };
      const project = from ? from.split("/")[0] : "default";
      state.profile.names.push({ name, description, models: [], project });
      return { ok: true, name: `${project}/${name}` };
    },
    "/api/profile/rename"({ name, to }) {
      const [project, profile] = name.split("/");
      state.profile.names.find(p => p.project === project && p.name === profile).name = to;
      return { ok: true, name: `${project}/${to}` };
    },
    "/api/profile/delete"({ name }) {
      state.profile.names = state.profile.names.filter(p => `${p.project}/${p.name}` !== name);
      return { ok: true, name: "" };
    },
    "/api/projects/import"() { return { ok: true, file: "projects/imported.toml", profiles: 2 }; },
    "/api/fit"({ model: id, profile, ctx, slots }) {
      if (id && fitted[id]) return fitted[id];
      // As much as the redesign's sample: a model that grows with its context.
      const context_mib = id ? Math.round((ctx ?? 16384) * (slots ?? 1) * 0.0225) : 1280, model_mib = id ? Math.round((find(id)?.size ?? 0) / 1048576 * (id === GRADER ? 0.19 : 0.9)) : 6900, total = model_mib + context_mib + 310;
      return { ok: true, error: null, models: [{ id: id ?? WRITER, model_mib, context_mib, compute_mib: 310, total_mib: total, error: null }], total_mib: total, card_mib: 10240,
        other_used_mib: 700, margin_mib: 600, verdict: total + 700 > 10240 ? "spills" : total + 1300 > 10240 ? "tight" : "fits", text: `${profile ?? id} needs ${(total / 1024).toFixed(1)} GB.` };
    },
    "/api/probe"({ model: m, top }) {
      const t = (text, p, entropy) => ({ text, p, entropy, alternatives: [{ text, p }, { text: " a", p: (1 - p) / 2 }] });
      return { ok: true, error: null, model: m, tokens: [t("The", 0.98, 0.1), t(" lantern", 0.41, 1.9), t(" went", 0.62, 1.2), t(" out", 0.12, 3.1), t(".\n", 0.9, 0.4)], mean_entropy: 1.34, text: "The lantern went out.", top };
    },
    "/api/bench/start"(b) {
      state.bench = { id: 1, status: "running", project: b.project, profile: b.profile, model: b.model, step: "cache-type-k = q8_0, sample 2", done: 3, total: 12, error: null, recommended: null, keep: null, keep_where: null, advice: "",
        results: [{ change: null, samples: 3, tps: 23.1, tps_low: 22.8, tps_high: 23.4, ttft_ms: 4100, total_tps: 20, vram_mib: 9900, spill_mib: 312, same_output: null, error: null }] };
      return { ok: true, bench: state.bench };
    },
    "/api/bench/cancel"() { state.bench.status = "cancelled"; return { ok: true }; },
  };

  /** The last 15 minutes: spells of reading and writing, a line of waiting, and a hole when the program was closed. */
  const live = () => {
    const models = {}, end = now(), start = end - 900;
    for (const m of state.models.filter(m => m.status === "loaded")) {
      const base = m.id === WRITER ? 23 : 51, x = models[m.id] = { t: [], tps: [], queued: [], slots: (m.stats?.slots ?? []).map(() => []) };
      for (let t = start; t <= end; t += 2) {
        const at = t - start;
        if (at > 300 && at < 360) continue;
        const w = Math.sin(at / 40), code = w > -0.3 ? 2 : w > -0.7 ? 1 : 0;
        x.t.push(t); x.tps.push(code === 2 ? +(base + 3 * w).toFixed(1) : 0); x.queued.push(w > 0.8 ? 1 : 0);
        x.slots.forEach((s, i) => s.push(i ? 0 : code));
      }
    }
    return { ok: true, now: end, seconds: 900, models };
  };
  const history = q => {
    if (!q.get("metric")) return live();
    const to = +q.get("to"), from = +q.get("from"), n = 120, bucket_s = (to - from) / n, metric = q.get("metric");
    const unit = { tps: "tok/s", prompt_tps: "tok/s", ttft_p50: "ms", ttft_p95: "ms", vram: "MiB", spill: "MiB", gpu_util: "%", gpu_temp: "°C", ctx_used: "tokens", calls: "calls", speed_limit_pct: "%" }[metric];
    const base = { tps: 23, prompt_tps: 900, ttft_p50: 4100, ttft_p95: 9000, vram: 9300, spill: 200, gpu_util: 90, gpu_temp: 70, ctx_used: 9000, calls: 4, speed_limit_pct: 41 }[metric];
    const whole = ["vram", "spill", "gpu_util", "gpu_temp"].includes(metric);
    const line = (m, k) => ({ name: metric, model: m, unit, points: Array.from({ length: n }, (_, i) => ({ t: from + i * bucket_s,
      v: (i > 40 && i < 58) || i === 80 || i === 82 ? null : +(base * k * (1 + 0.12 * Math.sin(i / 5 + k))).toFixed(2) })) });
    let series = whole ? [line(null, 1)] : [line(WRITER, 1), line(GRADER, 1.8)];
    if (q.get("model")) series = series.filter(s => !s.model || s.model === q.get("model"));
    if (scene === "empty") series = [];
    return { ok: true, from, to, bucket_s, series };
  };
  const all = () => (scene === "empty" ? [] : Array.from({ length: 385 }, (_, i) => call(i + 1, i % 50 === 7 ? { status: "rejected", reason: "Too long.", gen_tps: null } : {})).concat(state.calls));
  const reads = {
    "/api/state": () => state,
    "/api/ping": () => ({ ok: true, app: "llama-dashboard", version: "0.9.0" }),
    "/api/calls"(q) {
      let c = all();
      for (const k of ["project", "model", "status"]) if (q.get(k)) c = c.filter(x => x[k] === q.get(k));
      if (q.get("before")) c = c.filter(x => x.id < +q.get("before"));
      return { ok: true, calls: c.slice(-(+q.get("n") || 200)) };
    },
    "/api/profile/ready"(q) {
      const m = (id, role, test) => ({ id, role, path: "", size_bytes: 1, status: "loaded", ctx_asked: 16384, ctx: 16384, slots_asked: 1, slots: 1, pid: 1, vram_dedicated_mib: 7105, vram_shared_mib: 312, vram_dedicated_at_load_mib: 7105, listed_in_v1_models: true, args: [], test });
      const [project, profile] = q.get("name").split("/");
      const check = { ok: true, profile, project, ready: false, problems: [`${WRITER} is too slow: 14.2 tok/s, needs 20.`], warnings: ["312 MiB spilled to system memory."], time: local(now()).replace("T", " "),
        models: [m(WRITER, "writer", { ok: false, tokens: 32, tps: 14.2, min_tps: 20, error: null, time: "" }), m(GRADER, "grader", { ok: true, tokens: 32, tps: 51, min_tps: null, error: null, time: "" })],
        server: null, gpu: { name: "RTX 3080", total_mib: 10240, used_mib: 9420, free_mib: 820 } };
      state.profile.check = check;
      return check;
    },
    "/api/projects": () => ({ ok: true, projects: state.projects }),
    "/api/history": history,
    "/api/runs": () => ({ ok: true, runs: scene === "empty" ? [] : [state.run, run(13, { summary: summary({ cancelled: 3, ok: 406, unknown_tokens: 3 }) }), run(12, { status: "failed", summary: summary({ calls: 80, ok: 61, rejected: 19, restarts: 3 }) })] }),
    "/api/runs/compare"(q) {
      return { ok: true, a: run(+q.get("a")), b: run(+q.get("b")), notes: ["The writer's context was 16,384 in run 13 and 12,288 in run 14."],
        rows: [{ label: "Output speed, typical", a: 23.1, b: 38.2, unit: "tok/s", change_pct: 65.4, better: "b" }, { label: "Calls refused", a: 2, b: 0, unit: "", change_pct: -100, better: "b" }, { label: "Card memory, most", a: 9900, b: 9100, unit: "MiB", change_pct: -8.1, better: null }] };
    },
    "/api/reuse": () => ({ ok: true, models: scene === "empty" ? [] : [{ model: WRITER, calls: 275, prompt_tokens: 1_900_000, reused_tokens: 90_000, reuse_pct: 4.5, advice: "Put the fixed instructions first." }] }),
  };

  const server = http.createServer(async (req, res) => {
    const url = new URL(req.url, "http://x"), q = url.searchParams;
    const json = (body, status = 200) => { res.writeHead(status, { "content-type": "application/json", "cache-control": "no-store" }); res.end(JSON.stringify(body)); };
    let text = "";
    for await (const part of req) text += part;
    const body = text ? JSON.parse(text) : {};
    if (url.pathname === "/mock") {
      if (req.method === "GET") return json(posts);
      if (body.scene) reset(body.scene);
      if ("delay" in body) delay = body.delay;
      if ("fail" in body) fail = body.fail;
      if ("fits" in body) fitted = body.fits;
      if ("ahead" in body) ahead = body.ahead;
      if ("frozen" in body) frozen = body.frozen;
      if ("stream" in body) { stream = body.stream; if (!stream) clients.forEach(c => c.destroy()); }
      // {patch: {"models.0.status": "loaded"}} sets single fields.
      for (const [at, v] of Object.entries(body.patch ?? {})) {
        const keys = at.split("."), last = keys.pop();
        keys.reduce((o, k) => o[k], state)[last] = v;
      }
      push();
      return json({ ok: true });
    }
    if (fail === "offline") return req.socket.destroy();
    if (url.pathname === "/api/events") {
      if (!stream) return json({ ok: false, error: "no stream" }, 503);
      res.writeHead(200, { "content-type": "text/event-stream", "cache-control": "no-store" });
      clients.add(res);
      res.on("close", () => clients.delete(res));
      return res.write(`event: state\ndata: ${JSON.stringify(state)}\n\n`);
    }
    if (req.method === "POST") {
      if (req.headers["x-llama-dash"] !== "1") return json({ ok: false, error: "The X-Llama-Dash header is missing." }, 403);
      posts.push({ path: url.pathname, body });
      if (delay) await new Promise(r => setTimeout(r, delay));
      if (fail) return json({ ok: false, error: fail });
      const holder = state.lease.holder;
      if (holder && body.confirm !== true && body.confirm !== holder.id && disturbs.includes(url.pathname)) {
        const who = state.projects.find(p => p.id === holder.project)?.name || holder.project;
        return json({ ok: false, needs_confirm: true, holder: holder.id, error: `${who} holds the card with ${holder.profile}. Going ahead ends its run 14.` }, 409);
      }
      const act = actions[url.pathname];
      if (!act) return json({ ok: false, error: "not found" }, 404);
      const answer = act(body);
      push();
      return json(answer);
    }
    if (/^\/api\/runs\/\d+\/report$/.test(url.pathname)) { res.writeHead(200, { "content-type": "text/html" }); return res.end("<h1>Report</h1>"); }
    if (/^\/api\/runs\/\d+$/.test(url.pathname)) return json({ ok: true, run: run(+url.pathname.split("/").pop()) });
    if (url.pathname.startsWith("/api/")) {
      const read = reads[url.pathname];
      return read ? json(read(q)) : json({ ok: false, error: "not found" }, 404);
    }
    const name = url.pathname === "/" ? "index.html" : path.basename(url.pathname);
    try {
      const data = await readFile(path.join(DIST, name));
      res.writeHead(200, { "content-type": TYPES[path.extname(name)] ?? "text/plain", "content-security-policy": CSP, "x-content-type-options": "nosniff" });
      res.end(data);
    } catch {
      res.writeHead(404).end("not found");
    }
  });
  return new Promise(done => server.listen(port, "127.0.0.1", () => {
    const at = `http://127.0.0.1:${server.address().port}`;
    done({ url: at, set: b => fetch(at + "/mock", { method: "POST", body: JSON.stringify(b) }), posts: async () => (await fetch(at + "/mock")).json(),
      close: () => { clearInterval(timer); server.closeAllConnections(); server.close(); } });
  }));
}

if (process.argv[1] === fileURLToPath(import.meta.url)) console.log((await start(+(process.argv[2] ?? 8781))).url);
