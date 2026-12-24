// Starts the real llama-dash in a folder of its own, with fake-llama-server in place of llama-server.
// Build both first:  bash crates/dash-ui/build.sh && cargo build --workspace
import { spawn } from "node:child_process";
import { existsSync } from "node:fs";
import { copyFile, mkdir, mkdtemp, open, readFile, rm, writeFile } from "node:fs/promises";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const EXE = process.platform === "win32" ? ".exe" : "";
const BUILT = process.env.DASH_BUILT ?? path.join(path.dirname(fileURLToPath(import.meta.url)), "../../../target/debug");
const DASH = path.join(BUILT, "llama-dash" + EXE), FAKE = path.join(BUILT, "fake-llama-server" + EXE);
/** Why these tests cannot run, or false. */
export const missing = [DASH, FAKE].every(existsSync) ? false : `no programs in ${BUILT}: run cargo build --workspace`;

const sleep = ms => new Promise(r => setTimeout(r, ms));
// Below the ports that systems give out by themselves, so that no model process takes one that is only watched.
const freePort = () => new Promise(done => {
  const port = 10000 + Math.floor(Math.random() * 8000);
  const s = net.createServer().once("error", () => done(freePort())).listen(port, "127.0.0.1", () => s.close(() => done(port)));
});
const portOpen = port => new Promise(done => { const s = net.connect(port, "127.0.0.1"); s.on("connect", () => { s.destroy(); done(true); }); s.on("error", () => done(false)); });

export async function start() {
  const dir = await mkdtemp(path.join(os.tmpdir(), "dash-page-")), at = (...p) => path.join(dir, ...p);
  const [port, router, watched, unused] = [await freePort(), await freePort(), await freePort(), await freePort()];
  for (const d of ["bin", "models", "projects"]) await mkdir(at(d));
  for (const n of ["fake-llama-server", "llama-fit-params"]) await copyFile(FAKE, at("bin", n + EXE));
  let ini = "version = 1\n\n[*]\nn-gpu-layers = 99\nc = 8192\n";
  for (const id of ["model-a", "model-b", "model-c"]) { await writeFile(at("models", id + ".gguf"), Buffer.alloc(1 << 20)); ini += `\n[${id}]\nmodel = ${at("models", id + ".gguf")}\n`; }
  await writeFile(at("models.ini"), ini + `\n[gone]\nmodel = ${at("models", "gone.gguf")}\n`);
  await writeFile(at("fake.json"), JSON.stringify({ load_ms: 50, gen_tps: 400 }));
  await writeFile(at("config.json"), JSON.stringify({ server_exe: at("bin", "fake-llama-server" + EXE), models_dir: at("models"), host: "127.0.0.1", router_port: router, dashboard_port: port,
    models_max: 2, default_ctx: 8192, default_gpu_layers: 99, extra_args: [], watch_ports: [watched, unused], watch_names: { [watched]: "sim" } }));
  await writeFile(at("profiles.json"), JSON.stringify({ small: { description: "two small models", models: [{ id: "model-a", role: "writer", ctx: 4096, slots: 1 }, { id: "model-b", role: "grader", ctx: 6144, slots: 2 }] } }));
  for (const id of ["one", "two"]) await writeFile(at("projects", id + ".toml"), `name = "Project ${id}"\n\n[profile.p]\nmodels = [{ role = "writer", id = "model-a", ctx = 4096, slots = 1 }]\n`);

  // A card for a machine that has none, or another one. (Windows looks for an .exe, so there it is the real card or nothing.)
  await writeFile(at("bin", "nvidia-smi"), "#!/bin/sh\necho 'RTX 3080, 4096, 10240, 35, 55'\n", { mode: 0o755 });
  const env = { ...process.env, PATH: at("bin") + path.delimiter + process.env.PATH, FAKE_LLAMA_CONFIG: at("fake.json") };
  const out = await open(at("out"), "a");
  const mine = [spawn(DASH, ["--dir", dir], { env, stdio: ["ignore", out.fd, out.fd] })];
  /** A server of somebody else on the watched port, started again if it was stopped. */
  const other = async () => {
    if (await portOpen(watched)) return;
    mine.push(spawn(at("bin", "fake-llama-server" + EXE), ["-m", at("models", "model-b.gguf"), "--port", String(watched), "-c", "4096", "--metrics"], { env, stdio: "ignore" }));
    while (!(await portOpen(watched))) await sleep(50);
  };
  await other();
  const url = `http://127.0.0.1:${port}`;
  const get = async p => (await fetch(url + p)).json();
  const post = async (p, body = {}) => (await fetch(url + p, { method: "POST", headers: { "content-type": "application/json", "x-llama-dash": "1" }, body: JSON.stringify(body) })).json();
  const close = async () => {
    // Stop ends the server that llama-dash started, which would otherwise live on, as it is meant to.
    await post("/api/server/stop", { confirm: true }).catch(() => {});
    for (const c of mine) if (c.exitCode == null && c.signalCode == null) { const gone = new Promise(r => c.once("exit", r)); c.kill(); await gone; }
    await out.close();
    await rm(dir, { recursive: true, force: true });
  };
  const end = Date.now() + 20_000;
  while (!(await get("/api/state").then(s => s.ready, () => false))) {
    if (Date.now() > end) { const said = await readFile(at("out"), "utf8"); await close(); throw new Error("llama-dash did not start: " + said); }
    await sleep(50);
  }
  /** One request straight to llama-server, as a project makes it. */
  const complete = (model, prompt, n = 16) => fetch(`http://127.0.0.1:${router}/v1/completions`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ model, prompt, max_tokens: n }) }).then(r => r.status);
  /** A client that leaves in the middle of a long answer. */
  const leave = async (model, prompt) => {
    const gone = new AbortController();
    const r = await fetch(`http://127.0.0.1:${router}/v1/completions`, { method: "POST", signal: gone.signal, headers: { "content-type": "application/json" }, body: JSON.stringify({ model, prompt, max_tokens: 3000, stream: true }) });
    await r.body.getReader().read();
    gone.abort();
  };
  /** Changes how the fake server behaves, at once. */
  const fake = c => writeFile(at("fake.json"), JSON.stringify({ load_ms: 50, gen_tps: 400, ...c }));
  /** The same to the server on the watched port. */
  const watchedWork = (prompt, n) => fetch(`http://127.0.0.1:${watched}/v1/completions`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ prompt, max_tokens: n }) }).then(r => r.status);
  return { url, fake, other, watchedWork, get, post, complete, leave, close, watched, addModel: id => writeFile(at("models", id + ".gguf"), Buffer.alloc(1 << 20)), readFile: n => readFile(at(n), "utf8") };
}
