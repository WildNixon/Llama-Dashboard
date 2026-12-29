// Every action, by mouse and by keyboard, in Chromium, against tests/mock.mjs.  Run after build.sh:  node --test tests/*.test.mjs
// Needs the `playwright` package, found the usual way or through NODE_PATH.
import { test } from "node:test";
import assert from "node:assert/strict";
import { SIZES, WRITER, SMALL, act, api, complaints, open, page, posted, tabTo, until, setup } from "./common.mjs";

setup();

// Each action: where it is, what it must send. `free` drops the lease first, so that nothing asks to confirm.
const ACTIONS = [
  { view: "overview", act: "start", path: "/api/server/start", body: {}, patch: { "server.phase": "stopped" } },
  { view: "overview", act: "stop", path: "/api/server/stop", body: {} },
  { view: "models", act: "load", id: SMALL, path: "/api/models/load", body: { model: SMALL } },
  { view: "models", act: "unload", id: WRITER, path: "/api/models/unload", body: { model: WRITER } },
  { view: "models", act: "unload-all", path: "/api/models/unload-all", body: {} },
  { view: "models", act: "rescan", path: "/api/models/rescan", body: {} },
  { view: "overview", act: "profile-apply", id: "novel-foundry/foundry-e2b", path: "/api/profile/apply", body: { name: "novel-foundry/foundry-e2b" } },
  { view: "projects", act: "profile-apply", id: "chat/helper", path: "/api/profile/apply", body: { name: "chat/helper" } },
  { view: "overview", act: "watched-stop", id: "8090", path: "/api/watched/stop", body: { port: 8090 } },
  { view: "performance", act: "allow", id: "L2", path: "/api/lease/allow", body: { id: "L2" } },
  { view: "log", act: "deny", id: "L2", path: "/api/lease/deny", body: { id: "L2" } },
  { view: "overview", act: "release", id: "L1", path: "/api/lease/release", body: { id: "L1" }, keep: true },
  { view: "projects", act: "projects-import", path: "/api/projects/import", body: {} },
  { view: "projects", act: "fit", id: "chat/helper", path: "/api/fit", body: { profile: "chat/helper" } },
  { view: "tools", act: "bench-start", path: "/api/bench/start", body: { project: "novel-foundry", profile: "foundry-e2b", model: WRITER, n_predict: 200, repeats: 3 } },
  { view: "tools", act: "bench-cancel", path: "/api/bench/cancel", body: {}, patch: { bench: { id: 1, status: "running", project: "chat", profile: "helper", model: SMALL, step: "x", done: 1, total: 9, results: [], advice: "" } } },
];
for (const width of SIZES) for (const how of ["mouse", "keyboard"]) {
  test(`every simple action works at ${width} px by ${how}`, async () => {
    for (const a of ACTIONS) {
      await api.set({ scene: "rich" });
      await api.set({ patch: { ...(a.keep ? {} : { "lease.holder": null }), ...a.patch } });
      await open(a.view, width);
      if (how === "mouse") await act(a.act, a.id).click();
      else { await tabTo(a.act, a.id); await page.keyboard.press("Enter"); }
      await until(`${a.act} was sent`, async () => (await posted(a.path)).length === 1);
      assert.deepEqual((await posted(a.path))[0], a.body, a.act);
    }
    assert.deepEqual(complaints, []);
  });

  test(`check, settings, probe and compare work at ${width} px by ${how}`, async () => {
    const press = async (name, id) => {
      if (how === "mouse") return act(name, id).click();
      await tabTo(name, id);
      await page.keyboard.press("Enter");
    };
    await open("overview", width);
    await press("profile-check", "novel-foundry/foundry-e2b");
    await page.getByText("foundry-e2b: not ready").waitFor();
    await page.getByText("test failed: 14.2 tok/s, needs 20").waitFor();

    await open("models", width);
    await press("settings-open", SMALL);
    await page.locator("[data-field=ctx]:focus").waitFor(); // focus goes into the panel
    await page.keyboard.type("12288");               // and its contents are selected
    await page.locator("[data-field=slots]").selectOption("2");
    await page.getByText("2 × 12,288 = 24,576 tokens kept in memory").waitFor();
    await page.locator("#live-fit").waitFor();
    assert.deepEqual((await posted("/api/fit")).at(-1), { model: SMALL, ctx: 12288, slots: 2 });
    await page.locator("#editor summary").focus();
    await page.keyboard.press("Enter");
    await press("fit", SMALL);
    await page.locator("#editor .answer[data-verdict=fits]").waitFor();
    await press("settings-save", SMALL);
    await page.getByText(`${SMALL}: context 12,288 per request, 2 slots.`).waitFor();
    assert.deepEqual(await posted("/api/models/settings"), [{ model: SMALL, ctx: 12288, slots: 2 }]);
    await until("nothing is left to save", async () => (await act("settings-save").innerText()) === "Saved");

    await open("tools", width);
    await page.locator("[data-field=prompt]").fill("Once upon a time");
    await press("probe");
    await page.getByText("Average doubt: 1.34 bits").waitFor();
    assert.deepEqual((await posted("/api/probe"))[0], { model: WRITER, prompt: "Once upon a time", n_predict: 64, top: 10 });

    await open("performance", width);
    await page.locator("[data-field=a] option").nth(2).waitFor({ state: "attached" });
    await press("compare");
    await page.locator("#compare-result").getByText("+65.4%").waitFor();
    assert.match(await page.locator("#compare-result").innerText(), /23.1 tok\/s[\s\S]*38.2 tok\/s[\s\S]*run 14/);
    assert.deepEqual(complaints, []);
  });
}

test("the grader's names lead to one control each, and choose what is sent", async () => {
  await open("tools");
  const field = name => page.locator(`[data-field=${name}]`);
  for (const name of ["model", "profile", "prompt"]) assert.equal(await field(name).count(), 1, name);
  await field("profile").selectOption("chat/helper");
  assert.equal(await field("model").inputValue(), SMALL, "a profile brings its model");
  await page.locator('[data-act=fit][data-id="chat/helper"]').click();
  await until("profile estimate", async () => (await posted("/api/fit")).length === 1);
  await page.locator(`[data-act=fit][data-id="${WRITER}"]`).waitFor({ state: "detached" });
  await field("model").selectOption(WRITER);
  await act("bench-start").focus();
  await page.keyboard.press("Enter");
  await page.getByText(`chat/helper does not use ${WRITER}. Choose one of its models: ${SMALL}.`).waitFor();
  await page.locator(`[data-act=fit][data-id="${WRITER}"]`).click();
  await until("model estimate", async () => (await posted("/api/fit")).length === 2);
  assert.deepEqual(await posted("/api/fit"), [{ profile: "chat/helper" }, { model: WRITER }]);
  await field("model").selectOption(SMALL);
  await api.set({ patch: { "lease.holder": null } });
  await act("bench-start").click();
  await until("speed test", async () => (await posted("/api/bench/start")).length === 1);
  const { project, profile, model } = (await posted("/api/bench/start"))[0];
  assert.deepEqual([project, profile, model], ["chat", "helper", SMALL]);

  await open("performance");
  await field("b").locator("option").nth(2).waitFor({ state: "attached" });
  await field("a").selectOption("12");
  await field("b").selectOption("13");
  await act("compare").click();
  await page.locator("#compare-result th", { hasText: "Run 12" }).waitFor();
  await open("models");
  await act("settings-open", SMALL).click();
  for (const name of ["ctx", "slots"]) assert.equal(await field(name).count(), 1, name);
  await field("slots").selectOption("5");
});

test("the speed test's changes and prompt are typed by keyboard alone, and sent", async () => {
  await open("tools");
  await api.set({ patch: { "lease.holder": null } });
  const type = async (name, text) => { await tabTo(name, null, "field"); await page.keyboard.type(text); };
  await type("bench-tests", "cache-type-k = q8_0");
  await page.keyboard.press("Enter");
  await page.keyboard.type("slots = 2");
  await type("bench-prompt", "Once upon a time");
  await tabTo("bench-start");
  await page.keyboard.press("Enter");
  await until("speed test", async () => (await posted("/api/bench/start")).length === 1);
  const { tests, prompt } = (await posted("/api/bench/start"))[0];
  assert.deepEqual([tests, prompt], [[{ setting: "cache-type-k", value: "q8_0" }, { setting: "slots", value: "2" }], "Once upon a time"]);
});

for (const width of SIZES) test(`profiles are added, renamed and deleted from the list at ${width} px`, async () => {
  await open("overview", width);
  const list = page.locator("[data-field=profile]");
  const shown = () => list.evaluate(e => e.options[e.selectedIndex].text);
  await until("the profile that is set up is shown", async () => await list.inputValue() === "novel-foundry/foundry-e2b");

  // A name that is taken is said in the form, which stays. What was typed outlives the readings that arrive.
  await list.selectOption("*add");
  assert.equal(await list.inputValue(), "novel-foundry/foundry-e2b", "an action is not a choice");
  await page.locator("[data-field=profile-name]:focus").waitFor();
  await page.locator("[data-field=profile-from]").selectOption("novel-foundry/foundry-e2b");
  await page.keyboard.type("foundry-e2b");
  await page.waitForTimeout(2500);
  await page.keyboard.press("Enter");
  await page.getByText("There is already a profile named 'foundry-e2b'.").waitFor();
  await page.locator("[data-field=profile-name]").fill("night");
  await act("profile-save").click();
  await until("the new profile is shown", async () => await list.inputValue() === "novel-foundry/night");
  assert.deepEqual((await posted("/api/profile/add")).at(-1), { name: "night", from: "novel-foundry/foundry-e2b", description: "" });
  assert.equal(await page.locator("[data-field=profile-name]").count(), 0);

  await list.selectOption("*rename");
  await page.locator("[data-field=profile-name]").fill("late");
  await page.keyboard.press("Enter");
  await until("the new name is shown", async () => await shown() === "late");
  assert.deepEqual(await posted("/api/profile/rename"), [{ name: "novel-foundry/night", to: "late" }]);

  await list.selectOption("*delete");
  await page.getByText("Delete “late” from projects/novel-foundry.toml?").waitFor();
  await act("profile-cancel").click();
  await list.selectOption("*delete");
  await page.keyboard.press("Tab");
  await act("profile-cancel").press("Escape");
  assert.deepEqual(await posted("/api/profile/delete"), [], "nothing is deleted without a yes");
  await list.selectOption("*delete");
  await act("profile-save").click();
  await until("another profile is shown", async () => await list.inputValue() !== "novel-foundry/late");
  assert.deepEqual(await posted("/api/profile/delete"), [{ name: "novel-foundry/late" }]);
  assert.equal(await list.locator("option", { hasText: "late" }).count(), 0);
  assert.equal(await page.evaluate(() => document.documentElement.scrollWidth - innerWidth), 0);
  assert.deepEqual(complaints, []);
});

test("with no profile at all one can still be added, from the models loaded", async () => {
  await api.set({ patch: { "profile.names": [], "profile.active": null, "profile.active_project": null } });
  await open("overview");
  const list = page.locator("[data-field=profile]");
  assert.equal(await list.locator('option[value="*delete"]').evaluate(o => o.disabled), true);
  await list.selectOption("*add");
  await page.locator("[data-field=profile-name]").fill("first");
  await act("profile-save").click();
  await until("it is shown", async () => await list.inputValue() === "default/first");
  assert.deepEqual(await posted("/api/profile/add"), [{ name: "first", from: null, description: "" }]);
  assert.deepEqual(complaints, []);
});

test("copies of two profiles with one name can be told apart", async () => {
  const names = ["default", "novel-foundry"].map(project => ({ name: "same", description: "", models: [], project }));
  await api.set({ patch: { "profile.names": names } });
  await open("overview");
  await page.locator("[data-field=profile]").selectOption("*add");
  const from = page.locator("[data-field=profile-from] option", { hasText: "Copy of" });
  assert.deepEqual(await from.allTextContents(), ["Copy of same (default)", "Copy of same (novel-foundry)"]);
});
