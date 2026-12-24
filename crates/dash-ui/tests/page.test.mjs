// Layout, contrast, charts, lists and empty states. In Chromium, against tests/mock.mjs.  Run after build.sh:  node --test tests/*.test.mjs
// Needs the `playwright` package, found the usual way or through NODE_PATH.
import { test } from "node:test";
import assert from "node:assert/strict";
import { GRADER, SIZES, SMALL, VIEWS, WRITER, act, api, complaints, open, page, posted, until, setup } from "./common.mjs";

setup();

test("defaults are saved under * and auto slots are sent as auto", async () => {
  await open();
  await act("settings-open", "*").click();
  await page.locator("[data-field=ctx]").fill("4096");
  await page.keyboard.press("Enter");
  await page.getByText("Defaults: context 4,096 per request, auto slots.").waitFor();
  assert.deepEqual((await posted("/api/models/settings"))[0], { model: "*", ctx: 4096, slots: "auto" });
});

test("bad numbers are refused beside the button, and nothing is sent", async () => {
  await open();
  await act("settings-open", SMALL).click();
  await page.locator("[data-field=ctx]").fill("12k");
  await act("settings-save", SMALL).click();
  await page.locator("tr.editor .note.error", { hasText: "whole number from 512 to 262144" }).waitFor();
  assert.deepEqual(await posted("/api/models/settings"), []);
});

test("a button that cannot be used says why, and sends nothing", async () => {
  await api.set({ patch: { "server.phase": "stopped" } });
  await open();
  assert.equal(await act("load", SMALL).getAttribute("aria-disabled"), "true");
  await act("load", SMALL).focus();
  await page.keyboard.press("Enter");
  await page.locator(`tr[data-id='${SMALL}'] .note`, { hasText: "Start the server first." }).waitFor();
  assert.deepEqual(await api.posts(), []);
});

test("a waiting Allow is in sight in every view, at every scroll position", async () => {
  for (const width of SIZES) for (const view of VIEWS) {
    await open(view, width);
    await page.evaluate(() => scrollTo(0, 1e6));
    await page.waitForTimeout(100);
    const box = await act("allow", "L2").boundingBox();
    assert.ok(box && box.y >= 0 && box.y + box.height < 844, `${view} at ${width}`);
    assert.equal(await page.locator("[data-act=allow][data-id=L2]").count(), 1);
    assert.match(await page.title(), /^Allow\?/);
  }
});

test("no sideways scroll, visible focus and readable text, light and dark, live and old", async () => {
  for (const colour of ["light", "dark"]) for (const width of SIZES) for (const view of VIEWS) {
    await open(view, width, colour);
    if (view === "history") await page.locator(".line").first().waitFor();
    if (view === "now") { await act("settings-open", WRITER).click(); await act("profile-check").click(); await page.locator("#check").waitFor(); }
    if (view === "tools") { await page.locator("[data-field=prompt]").fill("x"); await act("probe").click(); await page.locator("#probe-result").waitFor(); await act("fit").click(); await page.locator(".answer[data-verdict]").waitFor(); }
    const where = `${view} ${width} ${colour}`;
    assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), "sideways scroll: " + where);
    assert.deepEqual(await page.evaluate(faint), [], where);
    await page.evaluate(() => document.querySelector("main").classList.add("aged"));
    assert.deepEqual(await page.evaluate(faint), [], "old, " + where);
    for (let i = 0; i < 25; i++) {
      await page.keyboard.press("Tab");
      const f = await page.evaluate(() => { const e = document.activeElement, s = getComputedStyle(e), b = e.getBoundingClientRect(), h = document.querySelector("header");
        if (e === document.body) return null;
        const covered = !h.contains(e) && b.height < 300 && b.top < h.getBoundingClientRect().bottom - 1;
        return { what: e.outerHTML.slice(0, 90), ring: s.outlineStyle !== "none" && parseFloat(s.outlineWidth) >= 2, covered }; });
      if (f) assert.ok(f.ring && !f.covered, `${where}: ${JSON.stringify(f)}`);
    }
  }
});

/** Runs in the page: texts whose contrast with what lies behind them is under 4.5 to 1. */
function faint() {
  const ctx = document.createElement("canvas").getContext("2d", { willReadFrequently: true });
  const rgba = c => { ctx.clearRect(0, 0, 1, 1); ctx.fillStyle = c; ctx.fillRect(0, 0, 1, 1); const d = ctx.getImageData(0, 0, 1, 1).data; return [d[0], d[1], d[2], d[3] / 255]; };
  const over = (a, b) => [0, 1, 2].map(i => a[i] * a[3] + b[i] * (1 - a[3]));
  const lum = c => { const [r, g, b] = c.map(v => (v /= 255) <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4); return 0.2126 * r + 0.7152 * g + 0.0722 * b; };
  const out = new Set(), walk = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  while (walk.nextNode()) {
    const e = walk.currentNode.parentElement;
    if (!walk.currentNode.data.trim() || !e.checkVisibility() || e.closest(".hidden, option")) continue;
    const stack = []; let opacity = 1;
    for (let n = e; n; n = n.parentElement) { stack.unshift(rgba(getComputedStyle(n).backgroundColor)); opacity *= +getComputedStyle(n).opacity; }
    const back = stack.reduce((b, c) => over(c, b), [255, 255, 255]);
    const ink = rgba(e instanceof SVGElement ? getComputedStyle(e).fill : getComputedStyle(e).color); ink[3] *= opacity;
    const [hi, lo] = [lum(over(ink, back)), lum(back)].sort((x, y) => y - x);
    const ratio = (hi + 0.05) / (lo + 0.05);
    if (ratio < 4.5) out.add(`${ratio.toFixed(2)} ${e.tagName}.${e.className} ${walk.currentNode.data.slice(0, 30)}`);
  }
  return [...out];
}

test("no sideways scroll at widths between phone and desk", async () => {
  for (const width of [320, 760, 800, 960]) for (const view of VIEWS) {
    await open(view, width);
    if (view === "now") { await act("profile-check").click(); await page.locator("#check").waitFor(); }
    const over = await page.evaluate(() => document.documentElement.scrollWidth - innerWidth);
    assert.ok(over <= 0, `${view} at ${width}: ${over} px too wide`);
  }
});

test("charts leave gaps open, and read out by key and by pointer", async () => {
  await open("history");
  const chart = page.locator("[data-metric=tps]");
  await chart.locator(".line").first().waitFor();
  // Two models, each: a line, the long gap, a line, a lone point between two short gaps, a line.
  assert.equal(await chart.locator("polyline.line").count(), 6);
  assert.equal(await chart.locator("circle.lone").count(), 2);
  assert.match(await page.locator("[data-metric=speed_limit_pct] svg").last().innerHTML(), /100%/);
  await chart.locator(".frame").focus();
  await page.keyboard.press("Home");
  const first = await chart.locator(".readout").innerText();
  await page.keyboard.press("ArrowRight");
  assert.notEqual(await chart.locator(".readout").innerText(), first);
  for (let i = 0; i < 5; i++) await page.keyboard.press("PageDown");
  assert.match(await chart.locator(".readout").innerText(), /no reading/);
  const box = await chart.locator(".frame").boundingBox();
  await page.mouse.move(box.x + box.width * 0.8, box.y + 60);
  await until("pointer read-out", async () => /^At .*[\d.]+ tok\/s/s.test(await chart.locator(".readout").innerText()));
  await chart.locator("summary").click();
  await chart.locator("tbody tr").first().waitFor();
  assert.equal(await chart.locator("tbody tr").count(), 120);
  assert.match(await chart.locator("tbody").innerText(), /no reading/);
  // A filter keeps each model's colour.
  const colour = () => chart.locator("polyline").last().getAttribute("class");
  const before = await colour();
  await page.locator("main [name=model]").selectOption(GRADER);
  await until("one model", async () => (await chart.locator("polyline").count()) === 3);
  assert.equal(await colour(), before);
});

test("calls: filters, older pages, refusals in words", async () => {
  await open("calls");
  await until("a page", async () => (await page.locator("tbody tr").count()) === 100);
  await act("older").click();
  await until("two pages", async () => (await page.locator("tbody tr").count()) === 200);
  await page.locator("[name=status]").selectOption("rejected");
  await until("only refusals", async () => (await page.locator("tbody tr").count()) === 9);
  assert.equal(await page.locator("tbody tr.refused").count(), 9);
  await page.getByText("That is all of them.").waitFor();
  await page.locator("[name=model]").selectOption(SMALL);
  await page.getByText("No calls match.").waitFor();
});

test("an empty dashboard explains itself", async () => {
  await api.set({ scene: "empty" });
  await open();
  for (const t of ["The server is stopped.", "No models found.", "No profiles yet.", "The card is free.", "No finished calls yet.", "GPU stats unavailable"]) await page.getByText(t).first().waitFor();
  await open("history");
  await page.getByText("No readings in this time.").first().waitFor();
  await open("projects");
  await page.getByText("No projects yet.").waitFor();
  await open("tools");
  await act("bench-start").focus();
  await page.keyboard.press("Enter");
  await page.getByText("No profile to test.").waitFor();
  assert.deepEqual(await api.posts(), []);
  assert.deepEqual(complaints, []);
});

test("nothing is loaded from outside, and actions carry the header", async () => {
  const hosts = new Set();
  await open();
  page.on("request", r => hosts.add(new URL(r.url()).host));
  await page.reload();
  await page.locator("main section").first().waitFor();
  assert.deepEqual([...hosts], [new URL(api.url).host]);
  const [request] = await Promise.all([page.waitForRequest("**/api/models/rescan"), act("rescan").click()]);
  assert.equal(request.headers()["x-llama-dash"], "1");
});

test("Tab alone reaches every control of every view", async () => {
  for (const width of SIZES) for (const view of VIEWS) {
    await open(view, width);
    if (view === "history") await page.locator("[data-metric=calls] .line").first().waitFor();
    if (view === "now") await act("settings-open", SMALL).click();
    const wanted = await page.evaluate(() => {
      const all = [...document.querySelectorAll("header, main")].flatMap(e => [...e.querySelectorAll("button, input, select, textarea, a[href], summary, [tabindex='0']")]);
      all.forEach((e, i) => { e.nth = i; });
      return all.map(e => e.outerHTML.slice(0, 120));
    });
    await page.evaluate(() => { document.activeElement?.blur(); scrollTo(0, 0); });
    const reached = new Set();
    for (let i = 0; i < wanted.length + 5; i++) {
      await page.keyboard.press("Tab");
      reached.add(await page.evaluate(() => document.activeElement.nth ?? -1));
    }
    assert.deepEqual(wanted.filter((_, i) => !reached.has(i)), [], `${view} at ${width}`);
  }
});

test("token counts that are not known are never shown as 0", async () => {
  for (const width of SIZES) for (const view of ["now", "calls"]) {
    await open(view, width);
    const cells = nth => page.locator("table.calls tr[data-status=cancelled]").nth(nth).evaluate(tr => Object.fromEntries([...tr.cells].map(c => [c.dataset.label, c.innerText.trim()])));
    await page.locator("table.calls tr[data-status=cancelled]").nth(1).waitFor();
    const lost = await cells(0), waited = await cells(1);
    for (const k of ["Prompt tokens", "Reused", "Output tokens", "tok/s", "Prompt s", "Output s", "Total s"]) assert.match(lost[k], /not known$/, `${view} ${k}`);
    assert.match(lost.Result, /the client left before the end/);
    // This one left while it waited for a slot: it used none, and that is known.
    for (const k of ["Prompt tokens", "Reused", "Output tokens"]) assert.match(waited[k], /^0$/, `${view} ${k}`);
    assert.doesNotMatch(waited.Result, /not known/);
  }
  await open("history");
  await page.locator("tr[data-id='13']", { hasText: "Tokens not known for 3 calls, left out of the speed" }).waitFor();
  assert.doesNotMatch(await page.locator("tr[data-id='12']").innerText(), /not known/);
});

test("no speed reads 0 while a model works", async () => {
  const ZERO = /(^|[^\d.,])0(\.0+)? tok\/s/m;
  const says = async (what, text) => { await until(`${what} says ${text}`, async () => (await page.locator(what).innerText()).includes(text)); assert.doesNotMatch(await page.locator("body").innerText(), ZERO, text); };
  await open();
  const row = "tr[data-id='8090']", live = `.live[data-id='${WRITER}']`;
  const both = (tps_live, slot) => api.set({ frozen: true, patch: Object.fromEntries(["watched.0.stats", "models.1.stats"].flatMap(at => [[at + ".busy", 1], [at + ".tps_live", tps_live], ...Object.entries({ busy: true, tps: tps_live, ...slot }).map(([k, v]) => [`${at}.slots.0.${k}`, v])])) });
  await both(0, { activity: "reading", decoded: 0 });
  for (const at of [row, live]) await says(at, "reading its prompt");
  await both(0, { activity: "generating", decoded: 0 });
  await api.set({ patch: { "models.1.activity": "generating" } });
  for (const at of [row, live]) await says(at, "no output yet");
  await both(0, { activity: "generating", decoded: 40 });
  for (const at of [row, live]) await says(at, "speed not known yet");
  await both(31.5, { activity: "generating", decoded: 40 });
  for (const at of [row, live]) await says(at, "31.5 tok/s");
  // Some builds do not tell their slots while they read a prompt. What was read before must not pass for now.
  await api.set({ patch: { "watched.0.stats.busy": 0, "watched.0.stats.tps_live": 0, "watched.0.stats.slots_ok": false } });
  await says(row, "activity not known");
  await says(row, "It may be reading a long prompt.");
  assert.doesNotMatch(await page.locator(row).innerText(), /idle/);
});
