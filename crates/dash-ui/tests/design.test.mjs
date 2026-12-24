// What the redesign added: figures, context bar, filters, live fit, notice, timeline, tiles, log. In Chromium, against tests/mock.mjs.
// Run after build.sh:  node --test tests/*.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { GRADER, SMALL, WRITER, act, api, complaints, open, page, posted, setup, until } from "./common.mjs";

setup();
const state = async () => (await fetch(api.url + "/api/state")).json();
const text = at => page.locator(at).innerText();
const number = s => Number(s.replace(/[^\d.]/g, ""));

test("the four figures say what the state says", async () => {
  await open();
  const kpi = id => text(`[data-kpi=${id}]`);
  assert.match(await kpi("speed"), /23\.4\s*tokens \/ s\s*1 slot writing, 1 reading a prompt/);
  // Calls without known counts, and refused ones, read nothing that could be timed.
  assert.match(await kpi("reading"), /4\.2\s*s typical\s*Longest 4\.2 s in the last 13 calls/);
  assert.match(await kpi("waiting"), /1\s*request\s*Waiting about 12\.0 s so far/);
  assert.match(await kpi("memory"), /9\.2\s*of 10\.0 GB\s*0\.8 GB free/);
  assert.equal(await page.locator("[data-kpi=memory] .f-bad").count(), 1, "over 90% is marked");
  assert.match(await text("#server-info"), /127\.0\.0\.1:8080 · 2 of 2 models loaded · up 4h 1\dm/);
  assert.match(await text("#gpu"), /RTX 3080 97% · 71°C/);
  await api.set({ patch: { "models.0.stats.slots.0.busy": false, "models.0.stats.slots.0.phase": "idle", "models.0.stats.busy": 0, "models.1.stats.slots.0.busy": false, "models.1.stats.slots.0.phase": "idle", "models.1.stats.busy": 0, "models.1.stats.tps_live": 0, "models.1.stats.deferred": 0 } });
  await until("idle", async () => /0\.0\s*tokens \/ s\s*All slots idle/.test(await kpi("speed")) && /Nothing is waiting/.test(await kpi("waiting")));
});

test("the context bar's parts add up and agree with the state", async () => {
  await api.set({ frozen: true });
  await open();
  for (const id of [GRADER, WRITER]) {
    const s = (await state()).models.find(m => m.id === id).stats.slots[0];
    const slot = page.locator(`.live[data-id='${id}'] .slot`);
    await slot.locator("summary").click();
    const part = async p => number(await slot.locator(`[data-part=${p}]`).innerText());
    const [cached, fresh, written, free] = [await part("cached"), await part("new"), await part("written"), await part("free")];
    assert.deepEqual([cached, written, free], [s.cached, s.decoded, s.n_ctx - s.ctx_used]);
    assert.equal(cached + fresh + written + free, s.n_ctx);
    const widths = await slot.locator(".bar i").evaluateAll(l => l.map(i => parseFloat(i.style.width)));
    const want = [cached, fresh, written, free].filter(n => n).map(n => 100 * n / s.n_ctx);
    widths.forEach((w, i) => assert.ok(Math.abs(w - want[i]) < 0.01, `${w} for ${want[i]}`));
    assert.equal(widths.length, want.length);
    // As drawn, too: no gap and no least width takes from the shares.
    const drawn = await slot.locator(".bar").evaluate(b => [...b.children].map(i => 100 * i.getBoundingClientRect().width / b.getBoundingClientRect().width));
    drawn.forEach((w, i) => assert.ok(Math.abs(w - want[i]) < 0.3, `${w} drawn for ${want[i]}`));
    const label = await slot.locator(".bar").getAttribute("aria-label");
    assert.deepEqual(label.match(/\d[\d,]*/g).map(number), [cached, fresh, written, free]);
    assert.match(await slot.innerText(), /task 707\d · temperature 0\.80 · top-p 0\.95 · min-p 0\.05 · top-k 40 · repeat penalty 1\.00 · no output limit/);
  }
  assert.match(await text(`.live[data-id='${WRITER}']`), /Spilled to system memory\s*312 MiB[\s\S]*Of the card's speed limit\s*41%/);
});

test("an opened slot stays open through updates", async () => {
  await open();
  const slot = page.locator(`.live[data-id='${WRITER}'] details.slot`);
  await slot.locator("summary").click();
  const before = await slot.locator("[data-part=written]").innerText();
  await until("the next reading", async () => (await slot.locator("[data-part=written]").innerText()) !== before);
  assert.equal(await slot.evaluate(d => d.open), true);
});

test("models: search and filters", async () => {
  await open("models");
  const shown = () => page.locator("table.models tbody tr").evaluateAll(l => l.map(r => r.dataset.id));
  assert.match(await text("[data-filter=all]"), /All 5/);
  await page.locator("[data-filter=loaded]").click();
  await until("two loaded", async () => (await shown()).length === 2);
  await page.locator("[data-filter=vision]").click();
  await until("one with vision", async () => (await shown()).join() === SMALL);
  await page.locator("[data-field=model-search]").fill("gemma");
  await page.getByText("No model matches. Clear the search or pick All.").waitFor();
  await page.locator("[data-filter=all]").click();
  await until("by part of a name, in any case", async () => (await shown()).join() === GRADER);
  await page.locator("[data-field=model-search]").fill("");
  // Memory is the process's own, and nothing is made up for the others.
  const memory = id => text(`tr[data-id='${id}'] [data-label=Memory]`);
  assert.equal(await memory(WRITER), "6.9 GB");
  assert.equal(await memory(SMALL), "–");
});

test("the settings panel shows whether a change fits, before saving", async () => {
  await open("models");
  await act("settings-open", WRITER).click();
  const fit = page.locator("#live-fit");
  const verdict = v => until(v, async () => (await fit.getAttribute("data-verdict", { timeout: 6000 })) === v);
  await verdict("fits");
  const says = async re => assert.match(await fit.innerText(), re);
  await says(/Other programs 0\.7 GB\s*Other loaded models 1\.6 GB\s*This model about 6\.9 GB\s*10\.0 GB card[\s\S]*Fits, with 0\.8 GB to spare\./);
  assert.equal(await act("settings-save").innerText(), "Saved");
  await page.locator("[data-ctx='32768']").click();
  await page.getByText("Working out whether it fits…").waitFor();
  await verdict("tight");
  await says(/Fits, but only just: 0\.4 GB to spare\./);
  assert.equal(await act("settings-save").innerText(), "Save and reload");
  await page.locator("[data-slots='2']").click();
  await page.getByText("2 × 32,768 = 65,536 tokens kept in memory").waitFor();
  await verdict("beside");
  await says(new RegExp(`Fits by itself, but not beside ${GRADER}, which is loaded now: about 0.3 GB short\\.`));
  await page.locator("[data-slots='4']").click();
  await verdict("spills");
  await says(/Does not fit: about 0\.1 GB short, even with nothing else loaded\./);
  assert.doesNotMatch(await fit.innerText(), /Other loaded models/);
  // The bar has the figures of the sentence: what the parts leave free is what there is to spare.
  await act("settings-reset").click();
  await verdict("fits");
  const widths = await fit.locator(".bar i").evaluateAll(l => l.map(i => parseFloat(i.style.width)));
  assert.ok(Math.abs(100 - widths.reduce((a, w) => a + w) - 100 * 828 / 10240) < 0.5, String(widths));
  assert.equal(await page.locator("[data-field=ctx]").inputValue(), "16384");
  assert.deepEqual(await posted("/api/models/settings"), []);

  // One question for a burst of typing, and only the last answer counts.
  const asked = (await posted("/api/fit")).length;
  await page.locator("[data-field=ctx]").fill("");
  await page.locator("[data-field=ctx]").pressSequentially("20480", { delay: 60 });
  await until("asked", async () => (await posted("/api/fit")).at(-1).ctx === 20480);
  assert.equal((await posted("/api/fit")).length, asked + 1);

  // A model that is not loaded, beside both that are, then beside the one that is left.
  await act("settings-open", SMALL).click();
  await until("both are named", async () => (await fit.innerText().catch(() => "")).includes(`Fits by itself, but not beside ${GRADER} and ${WRITER}, which are loaded now: about 2.0 GB short.`));
  await api.set({ patch: { "models.1.status": "unloaded", "gpu.0.used_mib": 9420 - 7105 } });
  await verdict("fits");
  await says(/Other loaded models 1\.6 GB/);

  // What could not be measured is named, not guessed.
  await api.set({ patch: { "models.0.vram_dedicated_mib": null, "gpu.0.used_mib": 9420 }, fits: { [SMALL]: { ok: true, error: null, models: [], total_mib: 3000, card_mib: 10240, other_used_mib: null, margin_mib: 600, verdict: "fits", text: "" } } });
  await page.locator("[data-ctx='4096']").click();
  await page.getByText(`Whether it fits beside ${GRADER}, which is loaded now, is not known: that memory could not be measured.`).waitFor();
  await act("settings-open", "*").click();
  await page.getByText("Applies to every model without its own setting.").waitFor();
});

test("an open settings panel follows the card without a new estimate", async () => {
  await open("models");
  await act("settings-open", GRADER).click();
  const other = async () => (await page.locator("#live-fit").innerText().catch(() => "")).match(/Other programs (\d\.\d) GB/)?.[1];
  await until("an answer", async () => await other() !== undefined);
  const asked = (await posted("/api/fit")).length, before = Number(await other());
  const { used_mib } = (await (await page.request.get(new URL("/api/state", page.url()).href)).json()).gpu[0];
  await api.set({ patch: { "gpu.0.used_mib": used_mib - 512 } });
  await until("half a GB less", async () => Math.abs(before - Number(await other()) - 0.5) < 0.11);
  assert.equal((await posted("/api/fit")).length, asked);
});

test("an estimate pushed out by a newer one is asked for again, and an unknown one says why", async () => {
  await api.set({ fits: { [SMALL]: { ok: false, error: "A newer estimate was asked for, so this one was left out." } } });
  await open("models");
  await act("settings-open", SMALL).click();
  await until("asked", async () => (await posted("/api/fit")).some(b => b.model === SMALL));
  await page.getByText("Working out whether it fits…").waitFor();
  await api.set({ fits: {} });
  await page.locator("#live-fit").waitFor();
  await api.set({ fits: { [WRITER]: { ok: false, error: "llama-fit-params is not there." } } });
  await act("settings-open", WRITER).click();
  await page.getByText("Whether it fits is not known. llama-fit-params is not there.").waitFor();
});

test("the notice about waiting requests leads to that model's settings, and can be put away", async () => {
  await open();
  assert.match(await text("#advice"), /gemma-4-E2B-it-Q4_K_M has 1 slot\. Requests waited for a free slot 3 times in the last 5 minutes, the longest about 41 s\./);
  await act("advice-hide", GRADER).focus();
  await page.waitForTimeout(1300);
  assert.equal(await page.evaluate(() => document.activeElement.dataset.act), "advice-hide", "updates leave its buttons alone");
  await act("advice-hide", GRADER).click();
  // The other model has a request in line, which is news of its own.
  await until("next model", async () => (await page.locator("#advice").innerText().catch(() => "")).startsWith("Requests") && (await text("#advice")).includes(WRITER));
  assert.match(await text("#advice"), /A request is waiting now\./);
  await act("advice-open", WRITER).click();
  await page.locator("main#view-models").waitFor();
  assert.equal(await text("#ed-name"), WRITER);
  await act("advice-hide", WRITER).click();
  await until("gone", async () => (await page.locator("#advice").count()) === 0);
  await api.set({ patch: { "models.0.stats.waits.count": 4 } });
  await page.locator("#advice", { hasText: "4 times" }).waitFor();
});

test("performance: the timeline, the tiles, the ranges", async () => {
  await open("performance");
  assert.equal(await page.locator(`[data-perf="${GRADER}"]`).getAttribute("aria-pressed"), "true", "the first loaded model");
  await page.locator(`[data-perf="${WRITER}"]`).click();
  await page.locator("[data-lane='Slot 0'] rect.f-write").first().waitFor();
  assert.ok(await page.locator("[data-lane=Waiting] rect.f-wait").count() >= 3);
  assert.ok(await page.locator("[data-lane='Slot 0'] rect.f-read").count() >= 3);
  assert.match(await text("#lanes-sum"), /Slots were busy \d+% of the time and requests waited \d times, the longest about 5\d s\./);
  // Nothing was read for a minute: no part of the timeline covers it, and the line has a gap.
  const [holes, pieces] = await page.evaluate(() => {
    const r = [...document.querySelectorAll("[data-lane='Slot 0'] rect")].map(e => [+e.getAttribute("x"), +e.getAttribute("x") + +e.getAttribute("width")]);
    return [r.filter(([a, b]) => a < 390 && b > 340).length, document.querySelectorAll("[data-metric=tps] polyline").length];
  });
  assert.equal(holes, 0);
  assert.equal(pieces, 2);
  const tile = id => text(`[data-tile=${id}]`);
  assert.match(await tile("reading"), /4\.2\s*s typical/);
  assert.equal(await page.locator("[data-tile=reading] .hist i").count(), 12);
  assert.match(await tile("reuse"), /1\d%\s*of prompt tokens[\s\S]*Put the fixed instructions first\./);
  assert.match(await tile("context"), /14,912\s*of 16,384 tokens[\s\S]*Consider a larger context/);
  assert.match(await tile("draft"), /65%\s*of guesses accepted[\s\S]*2,600 of 4,000/);
  await page.locator(`[data-perf="${GRADER}"]`).click();
  await until("no draft model", async () => /No guesses yet/.test(await tile("draft")));
  assert.match(await text("#speed-now"), /Reading its prompt/);
  await page.locator("[data-range='5min']").click();
  await page.locator("#lanes", { hasText: "5 min ago" }).waitFor();
  await page.locator("[data-field=range]").selectOption("720");
  await until("no timeline of a month", async () => (await page.locator("#lanes").count()) === 0);
  await page.locator("[data-metric=tps] .line").first().waitFor();
  assert.deepEqual(complaints, []);
});

test("long names of models wrap on a phone, and a model without a call says so", async () => {
  const id = "Some-Very-Long-Name-Of-A-Model-With-Many-Parts-And-No-End-In-Sight-32B-Instruct-Q4_K_M";
  await api.set({ patch: { "models.0.id": id, "models.0.stats.tps_avg": 0 } });
  for (const view of ["overview", "models", "performance", "tools", "projects", "log"]) {
    await open(view, 390);
    if (view !== "log" && view !== "projects") await page.getByText(id).first().waitFor({ state: "attached" });
    assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), view);
  }
  await open("overview", 390);
  assert.match(await text(`.live[data-id='${id}']`), /Last call\s*none yet/);
});

test("the log: filters, search, Follow, and what the dashboard did", async () => {
  await open("log");
  assert.match(await text("#events li:first-child"), new RegExp(`04:11:02\\s*Loaded ${GRADER}`), "newest first");
  const lines = () => page.locator("#log > div").allInnerTexts();
  assert.equal((await lines()).length, 64);
  for (const [filter, n, one] of [["bad", 2, "out of memory"], ["load", 1, "loading model"], ["req", 62, "POST"]]) {
    await page.locator(`[data-logf=${filter}]`).click();
    await until(filter, async () => (await lines()).length === n);
    assert.ok((await lines()).some(l => l.includes(one)), filter);
  }
  assert.match(await text("[data-logf=bad]"), /Problems 2/);
  // A box of its own, as high with two lines as with many.
  const box = () => page.locator("#log").evaluate(l => [l.clientHeight, getComputedStyle(l).overflowY, l.tabIndex]);
  const small = await box();
  assert.ok(small[0] > 190 && small[1] === "auto" && small[2] === 0, String(small));
  await page.locator("[data-logf=all]").click();
  assert.deepEqual(await box(), small);
  await page.locator("[data-field=log-search]").fill("TASK 7");
  await until("found", async () => (await lines()).length === 2);
  assert.match(await text("#log-sum"), /2 of 64 recent lines shown/);
  await page.locator("[data-field=log-search]").fill("nowhere");
  await page.getByText("No line matches.").waitFor();
  await page.locator("[data-field=log-search]").fill("");
  const at = () => page.locator("#log").evaluate(l => [Math.round(l.scrollTop), Math.round(l.scrollHeight - l.clientHeight - l.scrollTop)]);
  await until("at the end", async () => (await at())[1] <= 1 && (await at())[0] > 0);
  const add = async (...more) => { const { log } = await state(); await api.set({ patch: { log: [...log, ...more] } }); };
  await add("a new line", "a new line");
  await until("both, though alike", async () => (await lines()).filter(l => l === "a new line").length === 2);
  await until("followed", async () => (await at())[1] <= 1);
  await act("follow").click();
  assert.equal(await text("[data-act=follow]"), "Paused");
  await page.locator("#log").evaluate(l => { l.scrollTop = 100; });
  await add("one more");
  await until("it is there", async () => (await lines()).includes("one more"));
  assert.ok(Math.abs((await at())[0] - 100) <= 1, "and does not move the reader");
  await act("follow").click();
  await until("back at the end", async () => (await at())[1] <= 1);
});

test("the group's name comes from the configuration, and the old addresses still work", async () => {
  await open();
  await page.getByText("Shiro servers").waitFor();
  await api.set({ patch: { "watched.0.group": "lab", "watched.1.group": "", "watched.2.group": "" } });
  await page.getByText("Lab servers").waitFor();
  await page.getByText("Watched servers").waitFor();
  assert.doesNotMatch(await page.locator("main").innerText(), /shiro/i);
  for (const [hash, view] of [["now", "overview"], ["calls", "performance"], ["history", "performance"]]) {
    await page.goto(`${api.url}/#${hash}`);
    await page.locator(`main#view-${view}`).waitFor();
    assert.equal(await page.locator("[data-tab][aria-current=page]").getAttribute("data-tab"), view);
  }
});

test("no element carries an inline style from the start, and one button starts or stops", async () => {
  assert.doesNotMatch(await (await fetch(api.url + "/")).text(), /style=/);
  await open();
  assert.equal(await page.locator("[data-act=start]").count(), 0);
  await api.set({ patch: { "lease.holder": null } });
  await act("stop").focus();
  await page.keyboard.press("Enter");
  await act("start").waitFor();
  assert.equal(await page.evaluate(() => document.activeElement.dataset.act), "start", "the focus stays on it");
  assert.equal(await page.locator("[data-act=stop]").count(), 0);
  assert.deepEqual(complaints, []);
});
