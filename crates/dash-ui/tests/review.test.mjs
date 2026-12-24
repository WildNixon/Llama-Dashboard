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
