// What a page that is left open must get right: updates, focus, errors, old readings. In Chromium, against tests/mock.mjs.  Run after build.sh:  node --test tests/*.test.mjs
// Needs the `playwright` package, found the usual way or through NODE_PATH.
import { test } from "node:test";
import assert from "node:assert/strict";
import { GRADER, SMALL, WRITER, act, api, open, page, posted, tabTo, until, setup } from "./common.mjs";

setup();

test("live updates leave focus, typed text, open forms and choices alone", async () => {
  await open("models");
  await act("settings-open", SMALL).click();
  await page.locator("[data-field=slots]").selectOption("3");
  const box = page.locator("[data-field=ctx]");
  await box.fill("");
  await box.pressSequentially("204", { delay: 20 });
  await page.evaluate(() => { document.activeElement.setSelectionRange(1, 1); document.activeElement.mark = 1; });
  // The model list, the queue and this very model all change beside the open settings.
  const models = [{ id: "AAA-new-first", status: "unloaded", ctx: 1, slots_conf: 1 }];
  await api.set({ patch: { "models.2.ctx": 999, "models.2.status": "loading", "lease.queue": [], notices: ["one", "two"] } });
  await api.set({ patch: { "models.4": models[0], "models.0.status": "unloading" } });
  await page.locator("tr[data-id=AAA-new-first]").waitFor();
  await page.waitForTimeout(2300); // at least two ordinary updates as well
  const now = await page.evaluate(() => { const e = document.activeElement; return [e.name, e.value, e.selectionStart, e.mark]; });
  assert.deepEqual(now, ["ctx", "204", 1, 1]);
  await page.keyboard.type("9");
  assert.equal(await box.inputValue(), "2904");
  assert.equal(await page.locator("[data-field=slots]").inputValue(), "3");

  await open();
  await page.locator("[name=profile]").selectOption("chat/helper");
  await api.set({ patch: { "profile.active": "foundry-e4b", "profile.names.0.description": "changed" } });
  await page.waitForTimeout(1200);
  assert.equal(await page.locator("[name=profile]").inputValue(), "chat/helper");

  await open("tools");
  const prompt = page.locator("[data-field=prompt]");
  await prompt.fill("half a sen");
  await page.locator("[name=model]").selectOption(GRADER);
  await prompt.focus();
  await api.set({ patch: { "models.0.status": "unloaded", "models.0.stats": null, "models.0.activity": null } });
  await page.getByText(`${GRADER} (not loaded)`).first().waitFor({ state: "attached" });
  await page.keyboard.press("End");
  await page.keyboard.type("tence");
  assert.equal(await prompt.inputValue(), "half a sentence");
  assert.equal(await page.locator("[name=model]").inputValue(), GRADER, "a choice must not move when its model unloads");
  await page.locator("[data-tab=log]").click();
  await page.locator("main#view-log").waitFor();
  await page.goBack();
  assert.equal(await page.locator("[data-field=prompt]").inputValue(), "half a sentence", "kept across views");

  // Unsaved settings survive a change of view and of model too, and do not pull the page to themselves on the way back.
  await page.locator("[data-tab=models]").click();
  await act("settings-open", SMALL).click();
  await page.locator("[data-field=ctx]").fill("777");
  await act("settings-open", WRITER).click();
  await until("the other model's own", async () => (await page.locator("[data-field=ctx]").inputValue()) === "16384");
  await act("settings-open", SMALL).click();
  await until("back again", async () => (await page.locator("[data-field=ctx]").inputValue()) === "777");
  await page.locator("[data-tab=log]").click();
  await page.locator("main#view-log").waitFor();
  await page.locator("[data-tab=models]").click();
  await until("panel is back", async () => (await page.locator("[data-field=ctx]").count()) === 1);
  assert.equal(await page.locator("[data-field=ctx]").inputValue(), "777");
  await page.waitForTimeout(150);
  assert.notEqual(await page.evaluate(() => document.activeElement.name), "ctx");
});

test("a focused button keeps focus while its action runs, and is locked", async () => {
  await api.set({ delay: 1500, patch: { "lease.holder": null } });
  await open("models");
  await act("load", SMALL).focus();
  await page.keyboard.press("Enter");
  await page.keyboard.press("Enter");
  await page.waitForTimeout(300);
  const mid = await page.evaluate(() => { const e = document.activeElement; return [e.dataset.id, e.getAttribute("aria-disabled")]; });
  assert.deepEqual(mid, [SMALL, "true"]);
  assert.equal(await act("stop").getAttribute("aria-disabled"), "false", "Stop stays usable meanwhile");
  await act("unload", SMALL).waitFor();
  assert.equal((await posted("/api/models/load")).length, 1);
  assert.equal(await page.evaluate(() => document.activeElement.dataset.id), SMALL);
});

test("409 opens a dialog that names who is disturbed, traps focus, and repeats with confirm", async () => {
  await open("overview", 390);
  await act("stop").focus();
  await page.keyboard.press("Enter");
  const dialog = page.locator("dialog[open]");
  await dialog.getByText("Novel Foundry holds the card with foundry-e2b. Going ahead ends its run 14.").waitFor();
  const seen = new Set();
  for (const key of ["Tab", "Tab", "Tab", "Shift+Tab", "Shift+Tab", "Shift+Tab"]) {
    seen.add(await page.evaluate(() => document.activeElement.closest("dialog") && document.activeElement.dataset.act));
    await page.keyboard.press(key);
  }
  assert.deepEqual([...seen].sort(), ["cancel", "confirm"]);
  await page.waitForTimeout(1200);
  assert.equal(await dialog.count(), 1, "an update must not close it");
  await page.keyboard.press("Escape");
  await dialog.waitFor({ state: "detached" });
  assert.deepEqual(await posted("/api/server/stop"), [{}]);
  assert.equal(await page.evaluate(() => document.activeElement.dataset.act), "stop", "focus goes back");

  await page.keyboard.press("Enter");
  await act("cancel").click();
  await page.keyboard.press("Enter");
  await dialog.waitFor();
  await tabTo("confirm");
  await page.keyboard.press("Enter");
  await page.locator("#server-pill", { hasText: "Server stopped" }).waitFor();
  assert.deepEqual((await posted("/api/server/stop")).at(-1), { confirm: true });
  assert.equal((await posted("/api/server/stop")).length, 4);
});

test("an error stays beside its button until dismissed or the action works", async () => {
  await api.set({ patch: { "lease.holder": null } });
  await open("models");
  const row = page.locator("tr[data-id='LFM2-8B-A1B-Q4_K_M']"), error = row.locator(".note.error");
  await act("load", "LFM2-8B-A1B-Q4_K_M").click();
  await error.getByText("not enough memory on the card").waitFor();
  assert.match(await error.innerText(), /ggml_cuda: out of memory/);
  await page.waitForTimeout(2500);
  assert.equal(await error.count(), 1);
  await error.locator("button").click();
  assert.equal(await error.count(), 0);
  await act("load", "LFM2-8B-A1B-Q4_K_M").click();
  await error.waitFor();
  await api.set({ patch: { "models.4.status": "unloaded" } });
  await act("load", "LFM2-8B-A1B-Q4_K_M").click();
  await act("unload", "LFM2-8B-A1B-Q4_K_M").waitFor();
  assert.equal(await error.count(), 0);
});

test("states differ in words", async () => {
  await open();
  const slot = id => page.locator(`.live[data-id='${id}'] .slot .status`).innerText();
  assert.equal(await slot(GRADER), "Reading prompt 43%");
  assert.equal(await slot(WRITER), "Writing");
  await api.set({ patch: { "models.1.activity": "not_answering", "models.0.stats.slots.0.activity": "idle", "models.0.stats.slots.0.busy": false, "models.0.stats.slots.0.phase": "idle", "models.0.stats.busy": 0 } });
  await until("idle", async () => (await slot(GRADER)) === "Idle");
  const card = page.locator(`.live[data-id='${WRITER}']`);
  await card.getByText("Not answering").waitFor();
  assert.match(await card.innerText(), /Speed now\s*not known/);
  assert.match(await card.innerText(), /Last reading\s*\d\d:\d\d:\d\d/);
  await open("models");
  const pill = id => page.locator(`tr[data-id='${id}'] .status`).innerText();
  assert.equal(await pill(WRITER), "Not answering");
  await api.set({ patch: { "models.0.activity": "reading", "models.0.stats.slots.0.activity": "reading", "models.0.stats.slots.0.busy": true, "models.0.stats.slots.0.prompt_progress": null } });
  await until("no percent when unknown", async () => (await pill(GRADER)) === "Reading prompt");
});

test("readings that stop are greyed and dated, and come back", async () => {
  await open();
  await api.set({ frozen: true });
  await page.locator("main.aged").waitFor({ timeout: 9000 });
  assert.match(await page.locator("#banner").innerText(), /No new readings\. Everything below is from \d\d:\d\d:\d\d, \d+s ago/);
  await page.evaluate(() => scrollTo(0, 1e6));
  assert.ok((await page.locator("#banner").boundingBox()).y >= 0, "the banner stays in sight");
  assert.match(await page.locator("#server-pill").innerText(), /was server running/);
  assert.match(await page.locator(`.live[data-id='${WRITER}']`).innerText(), /Speed now\s*not known/);
  assert.match(await page.locator("[data-kpi=speed]").innerText(), /Not known/);
  await api.set({ frozen: false });
  await page.locator("main:not(.aged)").waitFor();
  assert.equal(await page.locator("#banner").isVisible(), false);
});

test("no answer shows a banner, keeps trying, and recovers by itself", async () => {
  await open();
  await api.set({ stream: false, fail: "offline" });
  await page.locator("#banner", { hasText: "Launcher offline" }).waitFor({ timeout: 9000 });
  assert.match(await page.locator("#server-pill").innerText(), /Launcher offline/);
  assert.equal(await act("stop").getAttribute("aria-disabled"), "true");
  await page.locator("main.aged").waitFor();
  await api.set({ fail: null });
  await page.locator("#server-pill", { hasText: "Server running" }).waitFor({ timeout: 9000 });
  assert.equal(await page.locator("#banner").isVisible(), false);
  // Without the stream the state is polled.
  await api.set({ patch: { notices: ["came by polling"] } });
  await page.getByText("came by polling").waitFor();
  await api.set({ stream: true });
});

test("a page opened while nothing answers says so", async () => {
  await open();
  await api.set({ stream: false });
  await page.route("**/api/**", r => r.abort());
  await page.reload();
  await page.locator("#banner", { hasText: "Launcher offline" }).waitFor();
  assert.equal(await page.locator("main section").count(), 0, "no numbers are made up");
});
