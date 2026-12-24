// Layout, contrast, charts, lists and empty states. In Chromium, against tests/mock.mjs.  Run after build.sh:  node --test tests/*.test.mjs
// Needs the `playwright` package, found the usual way or through NODE_PATH.
import { test } from "node:test";
import assert from "node:assert/strict";
import { GRADER, SIZES, SMALL, VIEWS, WRITER, act, api, complaints, open, page, posted, until, setup } from "./common.mjs";

setup();

test("defaults are saved under * and shared slots are sent as auto", async () => {
  await open("models");
  await act("settings-open", "*").click();
  await page.locator("[data-field=ctx]").fill("4096");
  await page.keyboard.press("Enter");
  await page.getByText("Defaults: context 4,096 per request, shared slots.").waitFor();
  assert.deepEqual((await posted("/api/models/settings"))[0], { model: "*", ctx: 4096, slots: "auto" });
  await page.locator(".defaults", { hasText: "4,096 context · shared slots" }).waitFor();
});

test("bad numbers are refused beside the button, and nothing is sent", async () => {
  await open("models");
  await act("settings-open", SMALL).click();
  await page.locator("[data-field=ctx]").fill("12k");
  await page.locator("#editor .inset", { hasText: "whole number from 512 to 262144" }).waitFor();
  await act("settings-save", SMALL).click();
  await page.locator("#editor .note.error", { hasText: "whole number from 512 to 262144" }).waitFor();
  assert.deepEqual(await posted("/api/models/settings"), []);
});

test("a button that cannot be used says why, and sends nothing", async () => {
  await api.set({ patch: { "server.phase": "stopped" } });
  await open("models");
  assert.equal(await act("load", SMALL).getAttribute("aria-disabled"), "true");
  await act("load", SMALL).focus();
  await page.keyboard.press("Enter");
  await page.locator(`tr[data-id='${SMALL}'] .note`, { hasText: "Start the server first." }).waitFor();
  assert.deepEqual(await posted("/api/models/load"), []);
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
    if (view === "performance") await page.locator(".charts .line").first().waitFor();
    if (view === "models") { await act("settings-open", WRITER).click(); await page.locator("#live-fit").waitFor(); }
    if (view === "overview") { await act("profile-check").click(); await page.locator("#check").waitFor(); for (const s of await page.locator("details.slot summary").all()) await s.click(); }
    if (view === "tools") { await page.locator("[data-field=prompt]").fill("x"); await act("probe").click(); await page.locator("#probe-result").waitFor(); await act("fit").click(); await page.locator(".answer[data-verdict]").waitFor(); }
    const where = `${view} ${width} ${colour}`;
    assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), "sideways scroll: " + where);
    assert.deepEqual(await page.evaluate(faint), [], where);
    await page.evaluate(() => document.querySelector("main").classList.add("aged"));
    assert.deepEqual(await page.evaluate(faint), [], "old, " + where);
    for (let i = 0; i < 25; i++) {
      await page.keyboard.press("Tab");
      const f = await page.evaluate(() => { const e = document.activeElement, s = getComputedStyle(e), b = e.getBoundingClientRect(), h = document.querySelector(getComputedStyle(document.querySelector(".head")).display === "contents" ? ".alerts" : ".head");
        if (e === document.body) return null;
        const covered = !h.contains(e) && b.height < 300 && b.top < h.getBoundingClientRect().bottom - 1 && b.bottom > h.getBoundingClientRect().top + 1;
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
    if (view === "overview") { await act("profile-check").click(); await page.locator("#check").waitFor(); }
    // Each chart is drawn as wide as its place, neither cut off nor short.
    if (view === "performance") await until("charts as wide as their place", () => page.evaluate(() => { const l = [...document.querySelectorAll(".frame")].filter(f => f.clientWidth); return l.length > 5 && l.every(f => { const r = Math.max(...[...f.querySelectorAll("line.grid")].map(g => g.getBoundingClientRect().right)), e = f.getBoundingClientRect().right; return r <= e && r > e - 30; }); }));
    const over = await page.evaluate(() => document.documentElement.scrollWidth - innerWidth);
    assert.ok(over <= 0, `${view} at ${width}: ${over} px too wide`);
  }
});

test("charts leave gaps open, and read out by key and by pointer", async () => {
  await open("history"); // the address before the redesign
  await page.locator("[data-perf='']").click();
  await page.locator("[data-field=range]").selectOption("6");
  const chart = page.locator("[data-metric=tps]");
  await until("stored readings", async () => (await chart.locator(".line").count()) === 6);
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
  const other = page.locator("[data-metric=prompt_tps]");
  await until("the other chart too", async () => (await other.locator("polyline").count()) === 6);
  const colour = () => other.locator("polyline").last().getAttribute("class");
  const before = await colour();
  await page.locator(`[data-perf="${GRADER}"]`).click();
  await until("one model", async () => (await other.locator("polyline").count()) === 3);
  assert.equal(await colour(), before);
});

test("calls: filters, older pages, refusals in words", async () => {
  await open("performance");
  const rows = page.locator("table.calls tbody tr");
  await until("only the chosen model", async () => (await rows.count()) === 20 && (await rows.locator("th").allInnerTexts()).every(t => t.startsWith(GRADER)));
  await page.locator("[data-perf='']").click();
  await until("every model", async () => (await rows.locator("th").allInnerTexts()).some(t => t.startsWith(WRITER)));
  await act("older").click();
  await until("two pages", async () => (await rows.count()) === 40);
  await page.locator("[name=status]").selectOption("rejected");
  await until("only refusals", async () => (await rows.count()) === 9);
  assert.equal(await page.locator("table.calls tr.refused").count(), 9);
  await page.getByText("That is all of them.").waitFor();
  await page.locator("[name=project]").selectOption("chat");
  await page.getByText("No calls match.").waitFor();
});

test("an empty dashboard explains itself", async () => {
  await api.set({ scene: "empty" });
  await open();
  for (const t of ["Server stopped", "The server is not running.", "No profiles yet.", "The card is free.", "No finished calls yet.", "GPU stats unavailable"]) await page.getByText(t).first().waitFor();
  assert.match(await page.locator("[data-kpi=speed]").innerText(), /\n0\.0/);
  await open("models");
  await page.getByText("No models found.").waitFor();
  await open("performance");
  await page.getByText("No model is loaded. Charts appear here").waitFor();
  await page.locator(".charts").getByText("No readings in this time.").first().waitFor();
  await open("projects");
  await page.getByText("No projects yet.").waitFor();
  await open("log");
  for (const t of ["Nothing yet since the dashboard started.", "The server has not written anything yet."]) await page.getByText(t).waitFor();
  await open("tools");
  await act("bench-start").focus();
  await page.keyboard.press("Enter");
  await page.getByText("No profile to test.").waitFor();
  assert.deepEqual(await api.posts(), []);
  assert.deepEqual(complaints, []);
});

test("nothing is loaded from outside, and actions carry the header", async () => {
  const hosts = new Set();
  await open("models");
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
    if (view === "performance") { await page.locator("[data-metric=calls] .line").first().waitFor(); await page.locator("table.calls tbody tr").nth(19).waitFor(); }
    if (view === "models") { await act("settings-open", SMALL).click(); await page.locator("[data-field=ctx]").fill("5000"); await page.locator("#live-fit").waitFor(); }
    const wanted = await page.evaluate(() => {
      const all = [...document.querySelectorAll("header, main")].flatMap(e => [...e.querySelectorAll("button, input, select, textarea, a[href], summary, [tabindex='0']")]).filter(e => e.checkVisibility());
      all.forEach((e, i) => { e.nth = i; });
      return all.map(e => e.outerHTML.slice(0, 120));
    });
    // From the top of the page: Tab goes on from where the focus was.
    await page.evaluate(() => { document.body.tabIndex = -1; document.body.focus(); scrollTo(0, 0); });
    const reached = new Set();
    for (let i = 0; i < wanted.length + 5; i++) {
      await page.keyboard.press("Tab");
      reached.add(await page.evaluate(() => document.activeElement.nth ?? -1));
    }
    assert.deepEqual(wanted.filter((_, i) => !reached.has(i)), [], `${view} at ${width}`);
  }
});

test("token counts that are not known are never shown as 0", async () => {
  for (const width of SIZES) for (const view of ["overview", "performance"]) {
    await open(view, width);
    if (view === "performance") await page.locator("[data-perf='']").click();
    // The overview has the last six calls only: these two are made to be among them.
    else { const calls = (await (await fetch(api.url + "/api/state")).json()).calls; await api.set({ patch: { calls: calls.slice(0, 8) } }); }
    const lost = page.locator("table.calls tr[data-status=cancelled]", { hasText: "not known" });
    const waited = page.locator("table.calls tr[data-status=cancelled]").filter({ hasNotText: "not known" });
    await lost.waitFor();
    await waited.waitFor();
    const cells = row => row.evaluate(tr => Object.fromEntries([...tr.cells].map(c => [c.dataset.label, c.innerText.trim()])));
    const [a, b] = [await cells(lost), await cells(waited)];
    const full = view === "performance";
    for (const k of ["Prompt tokens", "Output tokens", "Speed", "Reading", "Total", ...(full ? ["From cache", "Writing"] : [])]) assert.match(a[k], /not known$/, `${view} ${k}`);
    assert.match(full ? a.Result : a.Model, /the client left before the end/);
    // This one left while it waited for a slot: it used none, and that is known.
    for (const k of ["Prompt tokens", "Output tokens", ...(full ? ["From cache"] : [])]) assert.match(b[k], /^0$/, `${view} ${k}`);
    await api.set({ scene: "rich" });
  }
  await open("performance");
  await page.locator("tr[data-id='13']", { hasText: "Tokens not known for 3 calls, left out of the speed" }).waitFor();
  assert.doesNotMatch(await page.locator("tr[data-id='12']").innerText(), /not known/);
});

test("no speed reads 0 while a model works", async () => {
  const ZERO = /(^|[^\d.,])0(\.0+)? tok\/s/m;
  const says = async (what, text) => { await until(`${what} says ${text}`, async () => (await page.locator(what).innerText()).includes(text)); assert.doesNotMatch(await page.locator("body").innerText(), ZERO, text); };
  await open();
  const row = "li[data-id='8090']", live = `.live[data-id='${WRITER}']`;
  await api.set({ patch: { "models.0.stats.busy": 0, "models.0.stats.slots.0": { id: 0, busy: false, n_ctx: 1, ctx_used: 0, decoded: 0, tps: 0, activity: "idle", phase: "idle", cached: 0 }, "models.0.activity": "idle" } });
  const phase = { reading: "reading", generating: "writing" };
  const both = (tps_live, slot) => api.set({ frozen: true, patch: Object.fromEntries(["watched.0.stats", "models.1.stats"].flatMap(at => [[at + ".busy", 1], [at + ".tps_live", tps_live], ...Object.entries({ busy: true, tps: tps_live, phase: phase[slot.activity], ...slot }).map(([k, v]) => [`${at}.slots.0.${k}`, v])])) });
  await both(0, { activity: "reading", decoded: 0 });
  for (const at of [row, live]) await says(at, "reading its prompt");
  await says("[data-kpi=speed]", "Reading a prompt");
  await both(0, { activity: "generating", decoded: 0 });
  await api.set({ patch: { "models.1.activity": "generating" } });
  for (const at of [row, live]) await says(at, "no output yet");
  await says("[data-kpi=speed]", "No output yet");
  await both(0, { activity: "generating", decoded: 40 });
  for (const at of [row, live]) await says(at, "speed not known yet");
  await both(31.5, { activity: "generating", decoded: 40 });
  for (const at of [row, live]) await says(at, "31.5 tok/s");
  // Some builds do not tell their slots while they read a prompt. What was read before must not pass for now.
  await api.set({ patch: { "watched.0.stats.busy": 0, "watched.0.stats.tps_live": 0, "watched.0.stats.slots_ok": false } });
  await says(row, "activity not known");
  await says(row, "It may be reading a long prompt.");
  assert.doesNotMatch(await page.locator(row).innerText(), /Idle|slots idle/);
});
