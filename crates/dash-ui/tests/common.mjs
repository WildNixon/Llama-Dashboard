// Shared by the browser tests: one API and one Chromium for each test file, one page for each test.
import { before, after, beforeEach, afterEach } from "node:test";
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { start as startMock } from "./mock.mjs";

const { chromium } = createRequire(import.meta.url)("playwright");
export const SIZES = [390, 1200];
export const VIEWS = ["overview", "models", "performance", "projects", "tools", "log"];
export const WRITER = "MN-12B-Mag-Mell-R1-Q4_K_M", GRADER = "gemma-4-E2B-it-Q4_K_M", SMALL = "Phi-4-mini-instruct-Q5_K_M";
export let api, browser, page, complaints;

/** Called once by each test file. `start` gives something with a `url` and `close`. */
export function setup(start = startMock, reset = () => api.set({ scene: "rich" })) {
  before(async () => { api = await start(); browser = await chromium.launch(); });
  after(async () => { await browser?.close(); await api?.close(); });
  beforeEach(async () => { await reset(); complaints = []; });
  afterEach(async () => { await page?.close(); page = null; });
}

export async function open(view = "overview", width = 1200, colorScheme = "light") {
  await page?.close();
  page = await browser.newPage({ viewport: { width, height: 844 }, colorScheme });
  page.setDefaultTimeout(6000);
  if (process.env.DBG) page.on("console", m => console.log("PAGE", m.text()));
  page.on("pageerror", e => complaints.push(e.message));
  page.on("console", m => { if (/Content Security|panicked/.test(m.text())) complaints.push(m.text()); });
  await page.goto(`${api.url}/#${view}`);
  await page.locator(`main#view-${{ now: "overview", calls: "performance", history: "performance" }[view] ?? view} section:visible`).first().waitFor();
}
export const act = (name, id) => page.locator(`[data-act="${name}"]` + (id == null ? "" : `[data-id="${id}"]`)).first();
export const posted = async path => (await api.posts()).filter(p => p.path === path).map(p => p.body);
export async function until(what, check) {
  const end = Date.now() + 6000;
  while (Date.now() < end) { if (await check()) return; await page.waitForTimeout(50); }
  assert.fail("never happened: " + what);
}
/** Reaches a control with Tab alone and presses it with the keyboard. */
export async function tabTo(name, id, kind = "act") {
  const want = [name, id ?? null];
  await page.evaluate(() => document.activeElement?.blur());
  for (let i = 0; i < 250; i++) {
    await page.keyboard.press("Tab");
    const at = await page.evaluate(k => [document.activeElement?.dataset[k], document.activeElement?.dataset.id ?? null], kind);
    if (at[0] === want[0] && (want[1] == null || at[1] === want[1])) return;
  }
  assert.fail(`Tab never reached ${want}`);
}
