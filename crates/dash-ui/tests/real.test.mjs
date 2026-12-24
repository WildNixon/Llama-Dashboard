// Every button once, against the real llama-dash with fake-llama-server behind it. Skipped when they are not built (see real.mjs).
// Needs the `playwright` package, found the usual way or through NODE_PATH.
import { test } from "node:test";
import assert from "node:assert/strict";
import { act, api, complaints, open, page, setup, tabTo, until } from "./common.mjs";
import { start as startMock } from "./mock.mjs";
import { missing, start } from "./real.mjs";

if (missing) test("the page on the real program", { skip: missing }, () => {});
else {
  setup(start, async () => { await api.post("/api/server/stop", { confirm: true }); await api.other(); }); // so that one failed story does not spoil the next
  for (const how of ["mouse", "keyboard"]) test(`every button works on the real program by ${how}`, { timeout: 180_000 }, () => story(how));
  test("the mock says what the real program says", { timeout: 60_000 }, sameWords);
}

const state = () => api.get("/api/state");
const model = async id => (await state()).models.find(m => m.id === id);
const holder = async () => (await state()).lease.holder;

async function story(how) {
  /** Presses a button, says yes when it asks, and waits for what it should do. */
  const press = async (name, id, done, asks = false) => {
    // The page hears of a change a moment after this test does.
    await until(`${name} ${id ?? ""} can be used`, async () => (await act(name, id).getAttribute("aria-disabled")) !== "true");
    // Nor does a person: a button that has just come to where another one was takes no click for a moment.
    if (how === "mouse") { await page.waitForTimeout(450); await act(name, id).click(); }
    else { await tabTo(name, id); await page.keyboard.press("Enter"); }
    if (asks) { await act("confirm").waitFor(); await act("confirm").focus(); await page.keyboard.press("Enter"); }
    if (done) await until(`${name} ${id ?? ""}: ${await page.locator("main").innerText().catch(() => "")}`.slice(0, 1500), done);
  };
  const says = (text, where = page) => where.getByText(text).first().waitFor();

  await open("models");
  await press("start", null, async () => (await state()).server.phase === "running" && (await state()).server.responsive);
  await press("load", "model-a", async () => (await model("model-a")).status === "loaded");
  await press("unload", "model-a", async () => (await model("model-a")).status === "unloaded");
  await press("load", "model-c", async () => (await model("model-c")).status === "loaded");
  await press("unload-all", null, async () => (await model("model-c")).status === "unloaded");
  await api.addModel(`late-${how}`);
  await press("rescan", null, async () => !!(await model(`late-${how}`)));
  await says(`late-${how}`);

  await press("settings-open", "model-b");
  await page.locator("[data-field=ctx]:focus").waitFor();
  const ctx = how === "mouse" ? 5120 : 6144;
  await page.keyboard.type(String(ctx));
  await page.locator("[data-field=slots]").selectOption("2");
  await page.locator("#live-fit", { hasText: process.platform === "win32" ? /about/ : /This model about 0\.\d GB[\s\S]*Fits, with 5\.\d GB to spare/ }).waitFor();
  await page.locator("#editor summary").focus();
  await page.keyboard.press("Enter");
  await press("fit", "model-b", () => page.locator("#editor .answer").count());
  await press("settings-save", "model-b", async () => { const m = await model("model-b"); return m.ctx === ctx && m.slots_conf === 2; });

  await open("projects");
  if (how === "mouse") {
    await press("projects-import", null, async () => (await state()).projects.some(p => p.profiles.some(q => q.name === "small")));
    await says("small");
  }
  await press("fit", "one/p", () => page.locator(".answer").count());
  await press("profile-apply", "one/p", async () => (await holder())?.project === "one" && (await holder()).status === "active", !!(await holder()));

  // Two projects have a profile `p`. Only one of them is set up.
  await until("the page says which", async () => (await page.locator(".profile", { hasText: "set up now" }).evaluateAll(l => l.map(e => e.dataset.id))).join() === "one/p");

  await open();
  await page.locator("[data-field=profile]").selectOption("one/p").catch(() => {});
  await press("profile-check", null, async () => (await state()).profile.check?.profile.endsWith("p"));
  const since = Date.now() / 1000 - 1; // times read from the log can be a tenth of a second off
  for (let i = 0; i < 3; i++) assert.equal(await api.complete("model-a", `Prompt number ${i}, ${how}`), 200);
  await api.leave("model-a", "A prompt whose client leaves, " + how);
  await until("calls are listed", async () => (await state()).calls.some(c => !c.tokens_known && c.profile === "p" && c.ts > since));

  // Both read a long prompt slowly, then write. No reading of the page may say 0 while they do.
  await open();
  await api.fake({ prompt_tps: 600, gen_tps: 60 });
  const long = Array.from({ length: 1800 }, (_, i) => `${how}${i}`).join(" ");
  const work = Promise.all([api.complete("model-a", long, 120), api.watchedWork(long, 120)]);
  let done = false;
  work.finally(() => { done = true; });
  const seen = { a: new Set(), w: new Set() };
  while (!done) {
    const text = await page.evaluate(port => [document.querySelector(".live[data-id=model-a]")?.innerText ?? "", document.querySelector(`li[data-id='${port}']`).innerText, document.body.innerText], api.watched);
    assert.doesNotMatch(text[2].replace(/0\.0\s*tokens \/ s\s*All slots idle/, ""), /(^|[^\d.,])0(\.0+)?\s*(tok\/s|tokens \/ s)/m);
    [seen.a, seen.w].forEach((set, i) => ["reading", "no output yet", "tok/s"].forEach(w => text[i].includes(w) && set.add(w)));
    await page.waitForTimeout(100);
  }
  assert.deepEqual(await work, [200, 200]);
  await api.fake({});
  // The bar of the call that is there now, against what the program says.
  await page.locator(".live[data-id=model-a] details.slot summary").click();
  await until("the bar agrees", async () => {
    const slot = (await model("model-a")).stats.slots[0];
    const [cached, fresh, written, free] = await page.locator(".live[data-id=model-a] [data-part]").evaluateAll(l => l.map(e => +e.innerText.replace(/\D/g, "")));
    return cached + fresh + written === slot.ctx_used && free === slot.n_ctx - slot.ctx_used;
  });
  for (const set of [seen.a, seen.w]) assert.ok(set.has("reading") && set.has("tok/s"), JSON.stringify([[...seen.a], [...seen.w]]));

  await open("performance");
  await page.locator("[data-perf=model-a]").click();
  await page.locator("[data-lane='Slot 0'] rect.f-read").first().waitFor();
  await page.locator("[data-lane='Slot 0'] rect.f-write").first().waitFor();
  assert.match(await page.locator("[data-tile=reading]").innerText(), /typical/);
  assert.match(await page.locator("[data-tile=reuse]").innerText(), /of prompt tokens/);
  assert.match(await page.locator("[data-tile=context]").innerText(), /of 4,096 tokens/);
  await page.locator("table.calls tr[data-status=ok]").nth(2).waitFor();
  await page.locator("table.calls tr[data-status=cancelled]", { hasText: "Tokens not known: the client left before the end." }).first().waitFor();

  await open("tools");
  await page.locator("[data-field=model]").selectOption("model-a");
  await press("fit", "model-a", () => page.locator(".answer").count());
  await page.locator("[data-field=prompt]").fill("Once upon a time");
  await press("probe");
  await says("Average doubt");
  await page.locator("[data-field=profile]").selectOption("one/p");
  await page.locator("[data-field=bench-n]").fill("16");
  await page.locator("[data-field=bench-repeats]").fill("1");
  await page.locator("[data-field=bench-tests]").fill("cache-type-k = q8_0");
  await page.locator("[data-field=bench-prompt]").fill("Once upon a time");
  await press("bench-start", null, async () => ["done", "failed"].includes((await state()).bench?.status), true);
  assert.equal((await state()).bench.status, "done", JSON.stringify((await state()).bench));
  await says("Advice:");
  await page.locator("[data-field=bench-n]").fill("4000");
  await page.locator("[data-field=bench-repeats]").fill("9");
  await press("bench-start", null, async () => (await state()).bench?.status === "running", !!(await holder()));
  // A person presses Cancel once it is on offer; the keyboard here is faster than the page's next reading.
  await until("Cancel is on offer", async () => (await act("bench-cancel").getAttribute("aria-disabled")) === "false");
  await press("bench-cancel", null, async () => (await state()).bench?.status === "cancelled");

  // The queue: one project asks, is refused, asks again, is let in, and gives the card back.
  await open();
  const ask = project => api.post("/api/lease", { project, profile: "p", ttl_s: 60 });
  const queued = async id => (await state()).lease.queue.find(l => l.id === id);
  if (!(await holder())) { const { lease } = await ask("one"); if ((await queued(lease.id))?.status === "needs_allow") await press("allow", lease.id); await until("one holds the card", async () => (await holder())?.project === "one" && (await holder()).status === "active"); }
  let { lease } = await ask("two");
  await press("deny", lease.id, async () => !(await queued(lease.id)));
  ({ lease } = await ask("two"));
  // The question comes when the card is free, not before.
  await press("release", (await holder()).id, async () => (await queued(lease.id))?.status === "needs_allow");
  await press("allow", lease.id, async () => (await holder())?.id === lease.id && (await holder()).status === "active");
  await press("release", lease.id, async () => !(await holder()));

  await open("performance");
  await page.locator("[data-field=range]").selectOption("6");
  await page.locator("[data-metric=calls] :is(.line, .lone)").first().waitFor();
  await page.locator("[data-field=a] option").nth(1).waitFor({ state: "attached" });
  await press("compare");
  await page.locator("#compare-result tbody tr").first().waitFor();
  const [report] = await Promise.all([page.context().waitForEvent("page"), press("report", null)]);
  await report.locator("h1").first().waitFor();
  await report.close();

  await open("log");
  await page.locator("#log > div").nth(5).waitFor();
  await page.locator("[data-logf=load]").click();
  await page.locator("#log", { hasText: "model-a" }).waitFor();
  await page.locator("#events", { hasText: "started llama-server" }).waitFor();

  await open();
  await press("watched-stop", String(api.watched), async () => !(await state()).watched[0].up);
  await press("stop", null, async () => (await state()).server.phase === "stopped");
  await until("the page says so", async () => (await act("start").getAttribute("aria-disabled")) !== "true");
  assert.deepEqual(complaints, []);
}

/** Every place where one of two answers has a field, or a kind of value, that the other lacks. */
function differ(real, mock, at, out) {
  const kind = v => (Array.isArray(v) ? "list" : v === null ? "null" : typeof v);
  if (real == null || mock == null) return out; // nothing to compare: many fields may be null
  if (kind(real) !== kind(mock)) return out.add(`${at}: ${kind(real)} really, ${kind(mock)} in the mock`);
  if (kind(real) === "list") {
    // Lists are compared as one entry that has every field any entry has.
    const all = l => l.every(v => kind(v) === "object") ? l.reduce((a, v) => { for (const k in v) a[k] ??= v[k]; return a; }, {}) : l[0];
    if (real.length && mock.length) differ(all(real), all(mock), at + "[]", out);
  } else if (kind(real) === "object" && !/(flags|settings|record|history\.models)$/.test(at)) {
    for (const k of new Set([...Object.keys(real), ...Object.keys(mock)])) {
      if (!(k in real)) out.add(`${at}.${k}: only in the mock`);
      else if (!(k in mock)) out.add(`${at}.${k}: only really`);
      else differ(real[k], mock[k], `${at}.${k}`, out);
    }
  }
  return out;
}

/** Asks both the same things in the same order. `[path, body, what the names are]`. */
async function sameWords() {
  const mock = await startMock(0);
  try {
    const post = async (at, p, body) => { const r = await fetch(at + p, { method: "POST", headers: { "x-llama-dash": "1", "content-type": "application/json" }, body: JSON.stringify({ confirm: true, ...body }) }); return r.json(); };
    const get = async (at, p) => (await fetch(at + p)).json();
    const out = new Set();
    const both = async (p, a, b) => {
      const [x, y] = [await (a ? post(api.url, p, a) : get(api.url, p)), await (b ? post(mock.url, p, b) : get(mock.url, p))];
      differ(x, y, p.split("?")[0], out);
      return [x, y];
    };
    const m = "model-a", w = "MN-12B-Mag-Mell-R1-Q4_K_M", g = "gemma-4-E2B-it-Q4_K_M";
    await both("/api/server/start", {}, {});
    await both("/api/models/load", { model: m }, { model: w });
    await both("/api/models/settings", { model: m, ctx: 4096, slots: 1 }, { model: w, ctx: 4096, slots: 1 });
    await both("/api/models/unload", { model: m }, { model: w });
    await both("/api/models/unload-all", {}, {});
    await both("/api/models/rescan", {}, {});
    await both("/api/profile/apply", { name: "one/p" }, { name: "novel-foundry/foundry-e2b" });
    await both("/api/fit", { profile: "one/p" }, { profile: "novel-foundry/foundry-e2b" });
    await both("/api/probe", { model: m, prompt: "x", top: 3 }, { model: g, prompt: "x", top: 3 });
    await api.complete(m, "One more");
    const lease = { project: "two", profile: "p" };
    await post(api.url, "/api/lease", lease);
    await until("there is a queue", async () => (await state()).lease.queue.length && (await state()).calls.length);
    await both("/api/state");
    const { id } = (await state()).lease.queue[0];
    await both("/api/lease/deny", { id }, { id: "L2" });
    await both("/api/lease/release", { id: (await holder()).id }, { id: "L1" });
    const again = (await post(api.url, "/api/lease", lease)).lease.id;
    await until("it needs an Allow", async () => (await state()).lease.queue[0]?.status === "needs_allow");
    await both("/api/lease/allow", { id: again }, { id: "L3" });
    await both("/api/bench/start", { project: "one", profile: "p", model: m, repeats: 1 }, { project: "chat", profile: "helper", model: w, repeats: 1 });
    await both("/api/bench/cancel", {}, {});
    await both("/api/watched/stop", { port: api.watched }, { port: 8090 });
    const to = Date.now() / 1000;
    for (const metric of ["tps", "calls", "vram", "ctx_used"]) {
      const [x, y] = await both(`/api/history?metric=${metric}&from=${to - 600}&to=${to}&points=50`);
      if (x.series[0] && x.series[0].unit !== y.series[0].unit) out.add(`${metric}: "${x.series[0].unit}" really, "${y.series[0].unit}" in the mock`);
    }
    const old = await both("/api/history?points=50");
    differ(Object.values(old[0].models)[0], Object.values(old[1].models)[0], "a model's history", out);
    await both("/api/fit", { model: m, ctx: 4096, slots: 1 }, { model: w, ctx: 4096, slots: 1 });
    const [x] = await both("/api/runs?n=5");
    for (const p of [`/api/runs/compare?a=${x.runs[0].id}&b=${x.runs[1].id}`, "/api/reuse?days=7", "/api/calls?n=5", "/api/projects", "/api/profile/ready?name=one/p", "/api/ping"]) await both(p);
    await both("/api/server/stop", {}, {});
    assert.deepEqual([...out], []);
  } finally { mock.close(); }
}
