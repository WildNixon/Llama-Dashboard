// The other findings of the review of 24 December (docs/reviews), one test each. In Chromium, against tests/mock.mjs.
import { test } from "node:test";
import assert from "node:assert/strict";
import { GRADER, SMALL, WRITER, act, api, open, page, posted, setup, until } from "./common.mjs";

setup();
const state = async () => (await fetch(api.url + "/api/state")).json();
const text = sel => page.locator(sel).first().innerText();

test("F4: the text that keeps a tested change is shown as the program gives it, with its place", async () => {
  const keep = 'flags = { cache-type-k = "q8_0", cache-type-v = "q8_0" }';
  const keep_where = `In projects/chat.toml, profile helper, in the entry of ${SMALL}: add this as a line of its own.`;
  const bench = { id: 1, status: "done", project: "chat", profile: "helper", model: SMALL, step: "", done: 12, total: 12, error: null, results: [],
    recommended: { setting: "cache-type", value: "q8_0" }, keep, keep_where, advice: "It is 9% faster." };
  await api.set({ patch: { bench } });
  await open("tools");
  assert.equal(await text("#bench-keep"), keep);
  assert.ok((await text("#bench-result")).includes(keep_where));
  assert.doesNotMatch(await text("#bench-result"), /cache-type = /);
  await page.locator("#bench-keep").click();
  assert.equal(await page.evaluate(() => getSelection().toString()), keep, "one click marks it all");
  await api.set({ patch: { bench: { ...bench, recommended: null, keep: null, keep_where: null } } });
  await page.locator("#bench-keep").waitFor({ state: "detached" });
  assert.doesNotMatch(await text("#bench-result"), /To keep it/);
});

test("F5: a check says whose profile it is when two have one name, and gives no role to the other's", async () => {
  const { profile, projects } = await state();
  const names = [...profile.names, { name: "foundry-e2b", description: "", models: [GRADER], project: "chat" }];
  await api.set({ patch: { "profile.names": names, "projects.2.profiles": [...projects[2].profiles, { ...projects[1].profiles[0] }] } });
  await open();
  const role = () => page.locator(`article[data-id="${GRADER}"] .tag`).allInnerTexts();
  await page.locator("[name=profile]").selectOption("chat/foundry-e2b");
  await act("profile-check").click();
  await until("the check", async () => /foundry-e2b \(Chat helper\): not ready/.test(await text("#check").catch(() => "")));
  assert.deepEqual(await role(), []);
  await page.locator("[name=profile]").selectOption("novel-foundry/foundry-e2b");
  await page.waitForTimeout(500);
  await act("profile-check").click();
  await until("the other", async () => /foundry-e2b \(Novel Foundry\): not ready/.test(await text("#check")));
  await until("its role", async () => (await role()).join() === "grader");
  // Which of the two is set up is told by the program, whoever holds the card.
  await api.set({ patch: { "profile.active_project": "chat", "lease.holder": null } });
  await until("set up now", async () => /set up now: foundry-e2b \(chat/i.test(await text("main")));
  await until("no role of the other", async () => (await role()).length === 0);
});

test("a project file's warnings are on its card in amber, and the project still works", async () => {
  await api.set({ patch: { "projects.2.warnings": ["projects/chat.toml, line 7: `min_tsp` means nothing here. Did you mean `min_tps`?"] } });
  await open("projects");
  const note = page.locator("article[data-id=chat] .note.warn");
  await note.getByText("line 7: `min_tsp` means nothing here.").waitFor();
  assert.equal(await page.locator("article[data-id=chat] .note.error").count(), 0);
  assert.equal(await page.locator("article[data-id=chat] .profile").count(), 1);
  assert.equal(await page.locator(".note.warn[role=status] .checks").count(), 1);
});

test("F7: a yes ends only the run it was told of; another holder is another question", async () => {
  const { lease } = await state();
  await open();
  await act("stop").click();
  const dialog = page.locator("dialog[open]");
  await dialog.getByText("Novel Foundry holds the card").waitFor();
  await api.set({ patch: { "lease.holder": { ...lease.holder, id: "L7", project: "chat", profile: "helper" } } });
  await act("confirm").click();
  await dialog.getByText("Chat helper holds the card with helper").waitFor();
  assert.deepEqual(await posted("/api/server/stop"), [{}, { confirm: "L1" }]);
  assert.notEqual((await state()).server.phase, "stopped");
  await act("confirm").click();
  await until("stopped", async () => (await posted("/api/server/stop")).length === 3);
  assert.deepEqual((await posted("/api/server/stop"))[2], { confirm: "L7" });
});

test("F7: a double click on Go ahead does not answer the next question", async () => {
  await api.set({ delay: 400 });
  await open("models");
  for (const id of [GRADER, WRITER]) await act("unload", id).click();
  await act("confirm").waitFor();
  await page.waitForTimeout(500); // both questions are waiting now
  const b = await act("confirm").boundingBox(), at = [b.x + b.width / 2, b.y + b.height / 2];
  await page.mouse.click(...at);
  await page.waitForTimeout(120);
  await page.mouse.click(...at);
  await page.waitForTimeout(900);
  assert.equal((await posted("/api/models/unload")).filter(b => b.confirm).length, 1);
  assert.ok(await act("confirm").isVisible(), "the second is still asked");
  await act("confirm").click();
  await until("both", async () => (await posted("/api/models/unload")).filter(b => b.confirm).length === 2);
});

test("F6: live updates keep at most 200 calls; older ones come by the button, and stay", async () => {
  await open("performance");
  await page.locator("[data-perf='']").click();
  const rows = () => page.locator("table.calls tbody tr").count();
  await until("a page", async () => await rows() >= 20);
  const { calls } = await state();
  let id = 401, all = calls;
  const live = async times => { for (let i = 0; i < times; i++) {
    all = [...all, ...Array.from({ length: 8 }, () => ({ ...calls[14], ts: Date.now() / 1000, id: id++ }))].slice(-60);
    await api.set({ patch: { calls: all } });
    await page.locator(`table.calls tr[data-id="${id - 1}"]`).waitFor();
  } };
  await live(30);
  assert.equal(await rows(), 200);
  await act("older").click();
  await until("older ones", async () => await rows() === 220);
  await live(2);
  assert.equal(await rows(), 220, "what was asked for by hand is not taken away");
});

test("F8: how many wait is not known while no model answers", async () => {
  await api.set({ patch: { "models.0.activity": "not_answering", "models.1.activity": "not_answering" } });
  await open();
  assert.match(await text("main"), /Waiting for a slot\s*Not known\s*The model does not answer/);
  assert.doesNotMatch(await text("main"), /Nothing is waiting/);
});

test("F9: the answer to a probe and to Will it fit? names what it is about, and goes when that changes", async () => {
  await open("tools");
  await page.locator("[data-field=prompt]").fill("Once upon a time");
  await act("probe").click();
  await page.getByText(`Written by ${WRITER}.`).waitFor();
  await page.locator("[data-field=fit-ctx]").fill("8192");
  await page.locator(`[data-act=fit][data-id="${WRITER}"]`).click();
  await page.getByText(`${WRITER}, context 8,192, slots as set`).waitFor();
  await page.locator("[data-field=fit-ctx]").fill("4096");
  await page.locator("#h-fit ~ .answer").waitFor({ state: "detached" });
  await act("fit", "novel-foundry/foundry-e2b").click();
  await page.getByText("Profile novel-foundry/foundry-e2b, with its own context and slots").waitFor();
  await open("models");
  await act("settings-open", SMALL).click();
  await page.locator("#editor summary").click();
  await act("fit", SMALL).click();
  await page.locator("#editor .answer").waitFor();
  await page.locator("[data-ctx='32768']").click();
  await page.locator("#editor .answer").waitFor({ state: "detached" });
});

test("F10: the advice about reuse says that it is about seven days", async () => {
  await open("performance");
  await page.locator(`[data-perf="${WRITER}"]`).click();
  await until("both spans", async () => /Of the last \d+ calls[\s\S]*Over 7 days: Put the fixed instructions first\./.test(await text("[data-tile=reuse]")));
});

test("F11: a finished run's charts are asked for again after an error, and none asks for everything since 1970", async () => {
  await open("performance");
  const asked = [];
  let broken = false;
  await page.route(/api\/history\?metric=/, r => { asked.push(r.request().url()); return broken ? r.abort() : r.continue(); });
  await page.locator("[data-field=range]").selectOption("run:13");
  await page.locator("[data-metric=vram] .line").first().waitFor();
  // Another range that cannot be read must not stand under the old lines.
  broken = true;
  await page.locator("[data-field=range]").selectOption("run:12");
  await page.locator("[data-metric=vram] .error").waitFor();
  assert.equal(await page.locator("[data-metric=vram] .line").count(), 0);
  broken = false;
  await page.waitForTimeout(6000);
  await page.locator("[data-metric=vram] .line").first().waitFor();
  assert.equal(await page.locator("[data-metric] .error").count(), 0);
  // Back to the view: the run is chosen, but the list of runs is not here yet.
  await page.locator("[data-tab=log]").click();
  await page.locator("main#view-log").waitFor();
  await page.locator("[data-tab=performance]").click();
  await page.locator("[data-metric=vram] .line").first().waitFor();
  assert.deepEqual(asked.filter(u => /from=0&/.test(u)), []);
  assert.equal(await page.locator("[data-field=range]").inputValue(), "run:12");
});

test("the live chart goes on asking, and the lists ask again when there is something new", async () => {
  const asked = [];
  await open("log");
  page.on("request", r => asked.push(new URL(r.url())));
  const times = (path, n) => asked.filter(u => u.pathname === path && (!n || u.searchParams.get("n") === n)).length;
  await page.locator("[data-tab=performance]").click();
  await until("three readings", () => times("/api/history") - asked.filter(u => u.searchParams.has("metric")).length >= 3);
  const [calls, tiles, runs] = [times("/api/calls", "20"), times("/api/calls", "300"), times("/api/runs")];
  const state = await (await fetch(api.url + "/api/state")).json();
  await api.set({ patch: { calls: [...state.calls, { ...state.calls.at(-1), id: 9000 }], run: { ...state.run, id: 90, status: "active" } } });
  await until("the lists", () => times("/api/calls", "20") > calls && times("/api/calls", "300") > tiles && times("/api/runs") > runs);
});

test("F11: a run older than the list has its own times", async () => {
  await open("performance");
  await page.locator("[data-field=range] option[value='run:12']").waitFor({ state: "attached" });
  const asked = [];
  await page.route(/api\/runs\?n=50$/, async r => { const v = await (await r.fetch()).json(); return r.fulfill({ json: { ...v, runs: v.runs.filter(x => x.id !== 12) } }); });
  await page.locator("[data-field=range]").selectOption("run:12");
  await page.locator("[data-metric=vram] .line").first().waitFor();
  page.on("request", r => { if (/metric=/.test(r.url())) asked.push(r.url()); });
  await page.locator("[data-tab=log]").click();
  await page.locator("[data-tab=performance]").click();
  await page.locator("[data-metric=vram] .line").first().waitFor();
  assert.deepEqual(asked.filter(u => /from=0&/.test(u)), []);
});

test("F11: slow live readings are shown all the same, and a restart shows in the run's row", async () => {
  await open("log");
  await page.route(/api\/history$/, async r => { const v = await r.fetch(); await new Promise(d => setTimeout(d, 2600)); return r.fulfill({ response: v }).catch(() => {}); });
  let restarts = 0;
  await page.route(/api\/runs\?n=50$/, async r => { const v = await (await r.fetch()).json(); v.runs[0].summary.restarts = restarts; return r.fulfill({ json: v }); });
  await page.locator("[data-tab=performance]").click();
  await page.locator("[data-metric=tps] .line").first().waitFor();
  const cell = page.locator("#h-runs ~ .tbl tbody tr").first().locator("[data-label=Restarts]");
  assert.equal(await cell.innerText(), "0");
  restarts = 3;
  const { run } = await state();
  await api.set({ patch: { run: { ...run, status: "failed" } } });
  await until("three restarts", async () => await cell.innerText() === "3");
});

test("F12: a clock set back does not stop the page", async () => {
  await open();
  await api.set({ patch: { "server.phase": "running" } });
  // The mock writes the time of day into each state; this one is ahead, and the next ones are not.
  await api.set({ ahead: 20, patch: {} });
  await page.waitForTimeout(1500);
  await api.set({ ahead: 0 });
  await page.waitForTimeout(1500);
  await api.set({ patch: { "server.phase": "stopped" } });
  await page.locator("#server-pill", { hasText: "Server stopped" }).waitFor({ timeout: 3000 });
});

test("F13: the live estimate goes on asking until it has an answer", async () => {
  const busy = { ok: true, error: "A newer estimate took this one's place.", models: [], total_mib: 0, card_mib: null, other_used_mib: null, margin_mib: 0, verdict: "unknown", text: "" };
  await api.set({ fits: { [SMALL]: busy } });
  await open("models");
  await act("settings-open", SMALL).click();
  await page.waitForTimeout(13_000);
  assert.match(await text("#editor"), /Working out whether it fits/);
  await api.set({ fits: {} });
  await page.locator("#live-fit").waitFor({ timeout: 7000 });
});

test("F14: what counts up is not told again and again", async () => {
  await open("performance");
  const words = await page.evaluate(async () => {
    const said = [];
    const live = e => { for (; e; e = e.parentElement) { const l = e.getAttribute("aria-live") ?? { alert: "assertive", status: "polite" }[e.getAttribute("role")]; if (l) return l !== "off"; } return false; };
    new MutationObserver(l => l.forEach(m => { const e = m.target.nodeType === 1 ? m.target : m.target.parentElement; if (e && live(e)) said.push(e.textContent.slice(0, 80)); }))
      .observe(document.body, { subtree: true, childList: true, characterData: true });
    await new Promise(d => setTimeout(d, 4500));
    return said;
  });
  assert.deepEqual(words, []);
  assert.match(await text(".allow"), /Waiting for/);
  // Whoever steps through the readings by keyboard hears each.
  await page.locator("[data-metric=vram] .frame").focus();
  await page.keyboard.press("ArrowLeft");
  assert.equal(await page.locator("[data-metric=vram] .readout").getAttribute("aria-live"), "polite");
});

test("F15: a check has the time alone, and a moment without readings leaves the view as it is", async () => {
  await open();
  await act("profile-check").click();
  await until("the time", async () => /checked \d\d:\d\d:\d\d/.test(await text("#check").catch(() => "")));
  await open("tools");
  await page.locator("[data-field=prompt]").focus();
  await api.set({ patch: { ready: false } });
  await page.waitForTimeout(400);
  await api.set({ patch: { ready: true } });
  await page.waitForTimeout(400);
  assert.equal(await page.evaluate(() => document.activeElement.dataset.field), "prompt");
});
