// What the review of 24 December found: the page must not change under the user's hand. In Chromium, against tests/mock.mjs.
import { test } from "node:test";
import assert from "node:assert/strict";
import { GRADER, SMALL, VIEWS, WRITER, act, api, open, page, posted, setup, until } from "./common.mjs";

setup();
const state = async () => (await fetch(api.url + "/api/state")).json();
const middle = async l => { const b = await l.boundingBox(); return [b.x + b.width / 2, b.y + b.height / 2]; };
const actions = async () => (await api.posts()).map(p => p.path).filter(p => p !== "/api/fit");

for (const [first, id, wait] of [["start", null], ["stop", null], ["unload", GRADER], ["load", SMALL]].flatMap(a => [100, 300, 500].map(w => [...a, w])))
  test(`a double click on ${first} does only that, ${wait} ms apart`, async () => {
    await api.set({ patch: { "lease.holder": null, ...(first === "start" ? { "server.phase": "stopped" } : {}) } });
    await open("models");
    await act(first, id).waitFor();
    const at = await middle(act(first, id));
    await page.mouse.click(...at);
    await page.waitForTimeout(wait);
    await page.mouse.click(...at);
    await page.waitForTimeout(300);
    assert.equal((await actions()).length, 1, String(await actions()));
    // A moment later the button does its new work.
    await page.waitForTimeout(700);
    await page.mouse.click(...await middle(first === "start" ? act("stop") : first === "stop" ? act("start") : act(first === "load" ? "unload" : "load", id)));
    await until("the other way", async () => (await actions()).length === 2);
  });

test("Enter held down presses once, and a second Enter is not for the button's new work", async () => {
  await api.set({ patch: { "lease.holder": null } });
  await open("models");
  await act("unload", GRADER).focus();
  for (let i = 0; i < 12; i++) { await page.keyboard.down("Enter"); await page.waitForTimeout(80); }
  await page.keyboard.up("Enter");
  assert.deepEqual(await actions(), ["/api/models/unload"]);
  await page.waitForTimeout(700);
  await page.keyboard.press("Enter");
  await until("loads", async () => (await actions()).length === 2);
  await page.waitForTimeout(150);
  await page.keyboard.press("Enter");
  await page.waitForTimeout(300);
  assert.equal((await actions()).length, 2);
});

test("a button that takes another's place takes no second click", async () => {
  const { lease } = await state();
  const waits = id => ({ ...lease.queue[0], id, project: "chat", status: "needs_allow" });
  await api.set({ patch: { "lease.queue": [waits("L8"), waits("L9")] } });
  await open("log");
  const at = await middle(act("deny", "L8"));
  await page.mouse.click(...at);
  await act("deny", "L8").waitFor({ state: "detached" });
  await page.mouse.click(...at);
  await page.waitForTimeout(300);
  assert.equal((await posted("/api/lease/deny")).length, 1);
});

test("what appears above the view does not move it under the pointer", async () => {
  const banner = on => ({ "server.responsive": !on });
  const waiting = on => ({ "models.0.stats.waits.count": on ? 3 : 0, "models.0.stats.waits.now": null, "models.1.stats.waits.now": null });
  for (const width of [1400, 1200, 900, 390]) for (const [name, what, at] of [["banner", banner, "#banner"], ["notice", waiting, "#advice"]]) for (const from of [0, 60]) {
    await api.set({ scene: "rich" });
    await api.set({ patch: { "lease.queue": [], ...waiting(false) } });
    await open("models", width);
    await page.evaluate(y => scrollTo(0, y), from);
    const row = act("load", SMALL), where = `${name} at ${width} from ${from}`;
    await row.scrollIntoViewIfNeeded();
    await page.waitForTimeout(100);
    const [x, y] = await middle(row);
    await page.mouse.move(x, y);
    for (const on of [true, false]) {
      await api.set({ patch: what(on) });
      await page.locator(at).waitFor({ state: on ? "visible" : "hidden" });
      assert.ok(Math.abs((await middle(row))[1] - y) < 2, `${where}, ${on}: ${(await middle(row))[1] - y} px`);
    }
  }
});

test("a click on what has only just come to its place is not taken", async () => {
  await api.set({ patch: { "lease.queue": [], "lease.holder": null, "models.0.stats.waits.count": 0, "models.1.stats.waits.now": null } });
  await open("models");
  await page.waitForTimeout(500);
  // The list itself changes: a model above goes, and Load of the next one slips to where Unload was.
  const { x, y } = await act("unload", WRITER).boundingBox(), at = [x + 20, y + 3];
  await page.mouse.move(...at);
  const { models } = await state();
  await api.set({ patch: { models: models.filter(m => m.id !== GRADER) } });
  await act("unload", GRADER).waitFor({ state: "detached" });
  await page.mouse.click(...at);
  await page.waitForTimeout(200);
  assert.deepEqual(await actions(), []);
  await page.waitForTimeout(400);
  await page.mouse.click(...at);
  await until("taken now", async () => (await actions()).length === 1);
  assert.deepEqual(await posted("/api/models/load"), [{ model: SMALL }]);
});

test("a notice that came while the user was busy is in sight once nobody aims", async () => {
  const quiet = { "lease.queue": [], "models.0.stats.waits.count": 0, "models.1.stats.waits.now": null };
  await api.set({ patch: quiet });
  await open("models");
  await page.mouse.move(400, 500);
  await api.set({ patch: { "models.0.stats.waits.count": 3 } });
  await page.locator("#advice").waitFor();
  assert.ok(await page.evaluate(() => scrollY) > 20);
  await until("back at the top", () => page.evaluate(() => scrollY === 0));
  // And when it goes, the empty room goes as well.
  const y = () => page.locator("#h-models").evaluate(e => e.getBoundingClientRect().y);
  await page.mouse.move(420, 500);
  const [was, dismissed] = [await y(), await act("advice-hide").count()];
  assert.equal(dismissed, 1);
  await api.set({ patch: { "models.0.stats.waits.count": 0 } });
  await page.locator("#advice").waitFor({ state: "detached" });
  assert.ok(Math.abs(await y() - was) < 2);
  await until("the room is given back", async () => await y() < was - 60);
});

test("a choice that is missing for a moment stays the user's", async () => {
  await open();
  await page.locator("[name=profile]").selectOption("chat/helper");
  const { profile, projects, models } = await state();
  const without = { "profile.names": profile.names.filter(n => n.project !== "chat"), projects: projects.filter(p => p.id !== "chat") };
  const box = name => page.locator(`[name=${name}]`).evaluate(s => [s.value, s.selectedOptions[0]?.text]);
  await api.set({ patch: without });
  await until("it says so", async () => (await box("profile"))[1] === "chat/helper (not there now)");
  for (const a of ["profile-apply", "profile-check"]) {
    assert.equal(await act(a).getAttribute("aria-disabled"), "true");
    assert.match(await act(a).getAttribute("title"), /chat\/helper is not there now/);
  }
  await api.set({ patch: { "profile.names": profile.names, projects } });
  await until("back", async () => (await box("profile"))[1] === "helper");
  assert.equal((await box("profile"))[0], "chat/helper");

  await open("tools");
  await page.locator("[name=profile]").selectOption("chat/helper");
  await page.locator("[name=model]").selectOption(SMALL);
  await api.set({ patch: { ...without, models: models.filter(m => m.id !== SMALL) } });
  await until("both say so", async () => (await box("profile"))[1].endsWith("(not there now)") && (await box("model"))[1].endsWith("(not there now)"));
  for (const b of ["fit", "probe", "bench-start"]) for (const l of await act(b).all()) assert.equal(await l.getAttribute("aria-disabled"), "true", b);
  assert.deepEqual(await api.posts(), []);
});

test("the settings panel stays with its model while models.ini lacks it", async () => {
  const { models } = await state();
  await open("models");
  await act("settings-open", SMALL).click();
  await page.locator("[data-field=ctx]").fill("7000");
  for (const left of [[], models.filter(m => m.id !== SMALL)]) {
    await api.set({ patch: { models: left } });
    await page.getByText("This model is not in models.ini now.").waitFor();
    assert.equal(await page.locator("#ed-name").innerText(), SMALL);
    await page.locator("[data-ctx='32768']").click();
    assert.equal(await act("settings-save").getAttribute("aria-disabled"), "true");
    await page.locator("[data-field=ctx]").press("Enter");
    await api.set({ patch: { models } });
    await page.getByText("This model is not in models.ini now.").waitFor({ state: "detached" });
    assert.equal(await page.locator("#ed-name").innerText(), SMALL);
    assert.equal(await page.locator("[data-field=ctx]").inputValue(), "32768");
  }
  assert.deepEqual(await posted("/api/models/settings"), []);
  // The same for the model of the charts.
  await open("performance");
  await page.locator(`[data-perf="${WRITER}"]`).click();
  await api.set({ patch: { models: [], calls: [] } });
  await page.waitForTimeout(400);
  assert.equal(await page.locator(`[data-perf="${WRITER}"]`).getAttribute("aria-pressed"), "true");
});

test("the quiet moment belongs to one spot: the next row takes a press right away", async () => {
  for (const wait of [0, 60, 150, 300, 600]) {
    await api.set({ scene: "rich" });
    await api.set({ patch: { "lease.holder": null } });
    await open("models");
    for (const [what, id] of [["unload", GRADER], ["unload", WRITER], ["load", SMALL]]) {
      await page.mouse.click(...await middle(act(what, id)));
      await page.waitForTimeout(wait);
    }
    await until(`all three, ${wait} ms apart`, async () => (await actions()).length === 3);
    assert.deepEqual(await actions(), ["/api/models/unload", "/api/models/unload", "/api/models/load"]);
  }
});

/** The page scrolled down or busy in some way, at the top or not, and then a notice comes. */
const notice = async (view, before, from = 0, media = {}) => {
  await api.set({ patch: { "lease.queue": [], "models.0.stats.waits.count": 0, "models.1.stats.waits.now": null } });
  await open(view);
  await page.emulateMedia(media);
  await page.evaluate(y => scrollTo(0, y), from);
  await page.mouse.move(400, 500);
  await before();
  const mark = page.locator("#h-models, #h-subject").first();
  const y = () => mark.evaluate(e => e.getBoundingClientRect().y);
  const was = await y();
  await api.set({ patch: { "models.0.stats.waits.count": 3 } });
  await page.locator("#advice").waitFor({ state: "attached" });
  return { was, y };
};
const told = () => page.locator("[data-act=notice-show]").isVisible();

for (const [name, view, before, from] of [
  ["scrolled down", "models", async () => {}, 260],
  ["a field in focus", "models", () => page.locator("[data-field=ctx]").focus({ preventScroll: true }), 0],
  ["a field in focus", "tools", () => page.locator("[data-field=fit-ctx]").focus({ preventScroll: true }), 0],
  ["text selected", "models", () => page.evaluate(() => getSelection().selectAllChildren(document.querySelector("#h-models"))), 0],
  ["a question open", "models", async () => { await act("unload-all").focus(); await page.keyboard.press("Enter"); await page.locator("dialog[open]").waitFor(); }, 0],
])
  test(`nobody is moved with ${name} on ${view}, not even after a rest: the header tells of the notice`, async () => {
    const { was, y } = await notice(view, before, from);
    await page.waitForTimeout(5800);
    assert.ok(Math.abs(await y() - was) < 2, `moved by ${await y() - was} px`);
    assert.ok(await told());
    const box = await page.locator("[data-act=notice-show]").boundingBox();
    assert.ok(box.y >= 0 && box.y + box.height < 300, "in sight");
    if (name === "a question open") { await page.keyboard.press("Escape"); await page.waitForTimeout(100); }
    await act("notice-show").click();
    assert.equal(await page.evaluate(() => scrollY), 0);
    await until("seen", async () => !await told());
    await page.locator("#advice").waitFor();
  });

test("the page goes back by itself only to where it was, and in one step for those who want no motion", async () => {
  await notice("models", async () => {}, 0, { reducedMotion: "reduce" });
  assert.ok(await told());
  await page.waitForTimeout(150); // the shift that kept the view still is over
  await page.evaluate(() => { window.steps = []; addEventListener("scroll", () => window.steps.push(Math.round(scrollY))); });
  await until("back at the top", () => page.evaluate(() => scrollY === 0));
  await page.waitForTimeout(300);
  assert.deepEqual(await page.evaluate(() => window.steps), [0]);
  assert.ok(!await told());
  // Scrolled by hand in the meantime: it stays there.
  await notice("models", async () => {});
  await page.mouse.wheel(0, 150);
  await page.waitForTimeout(200);
  const at = await page.evaluate(() => scrollY);
  await page.waitForTimeout(5500);
  assert.equal(await page.evaluate(() => scrollY), at);
});

test("Allow and Deny are in sight in every view, at every size and every scroll position", async () => {
  const sizes = [[1200, 844], [390, 844], [390, 520], [844, 390]];
  for (const [view, [width, height]] of [...VIEWS.flatMap(v => sizes.slice(0, 2).map(s => [v, s])), ...sizes.slice(2).map(s => ["models", s])]) {
    await open(view, width);
    await page.setViewportSize({ width, height });
    assert.equal(await page.locator("[data-act=allow][data-id=L2]").count(), 1);
    assert.match(await page.title(), /^Allow\?/);
    for (const y of [0, 300, 99999]) {
      await page.evaluate(y => scrollTo(0, y), y);
      await page.waitForTimeout(50);
      for (const a of ["allow", "deny"]) {
        const hit = await act(a, "L2").evaluate(b => { const r = b.getBoundingClientRect(); return b.contains(document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2)); });
        assert.ok(hit, `${a} in ${view} at ${width} x ${height}, scrolled to ${y}`);
      }
    }
  }
});
