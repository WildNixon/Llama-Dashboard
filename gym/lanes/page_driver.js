// Chromium for lane G6: reads one JSON line per command from stdin ({code, arg}), runs the code with `page`, `K` (the
// helpers below) and `arg`, and writes one JSON line back ({value} or {error}). It decides nothing.
const {chromium} = require('playwright');
const AsyncFunction = (async () => {}).constructor;

// Helpers that run inside the page.
const inPage = () => {
  const G = window.__gym = {};
  G.seen = e => { if (!e || !e.getClientRects().length) return false; if (e.checkVisibility && !e.checkVisibility()) return false; const s = getComputedStyle(e), r = e.getBoundingClientRect(); return s.visibility !== 'hidden' && r.width > 1 && r.height > 1; };
  G.label = e => [e.getAttribute('aria-label'), e.name, e.id, e.placeholder, e.title, ...[...(e.labels || [])].map(l => l.textContent)].filter(Boolean).join(' ').trim();
  G.key = e => [e.tagName, e.dataset.act || '', e.dataset.id || '', e.dataset.field || '', e.dataset.act ? '' : (G.label(e) || e.textContent || '').trim().slice(0, 40)].join('|');
  G.look = e => { const s = getComputedStyle(e); return [s.outlineStyle === 'none' || parseFloat(s.outlineWidth) === 0 ? 'none' : s.outlineStyle + s.outlineWidth + s.outlineColor, s.boxShadow, s.borderColor, s.backgroundColor, s.textDecorationLine].join('/'); };
  const cv = document.createElement('canvas'); cv.width = cv.height = 1; const cx = cv.getContext('2d', {willReadFrequently: true});
  G.rgba = c => { cx.clearRect(0, 0, 1, 1); cx.fillStyle = '#000'; cx.fillStyle = c; cx.fillRect(0, 0, 1, 1); const d = cx.getImageData(0, 0, 1, 1).data; return [d[0], d[1], d[2], d[3] / 255]; };
  const over = (a, b) => [0, 1, 2].map(i => a[i] * a[3] + b[i] * (1 - a[3])).concat(1);
  const lum = c => { const f = c.slice(0, 3).map(v => { v /= 255; return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4; }); return 0.2126 * f[0] + 0.7152 * f[1] + 0.0722 * f[2]; };
  // Every visible text and its contrast with what lies behind it. Text over a picture is counted, not judged.
  G.contrast = () => {
    const out = [], w = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT); let skipped = 0;
    for (let n; (n = w.nextNode());) {
      const e = n.parentElement, text = n.textContent.trim();
      if (!text || !G.seen(e) || e.closest('[disabled],[aria-disabled=true],[aria-hidden=true],script,style,noscript,option')) continue;
      const chain = []; let opacity = 1, picture = false;
      for (let x = e; x; x = x.parentElement) { const s = getComputedStyle(x); opacity *= parseFloat(s.opacity); const b = G.rgba(s.backgroundColor); if (!chain.some(c => c[3] === 1)) { if (s.backgroundImage !== 'none') picture = true; chain.push(b); } }
      if (picture) { skipped++; continue; }
      const dark = matchMedia('(prefers-color-scheme: dark)').matches && getComputedStyle(document.documentElement).colorScheme.includes('dark');
      let bg = dark ? [18, 18, 18, 1] : [255, 255, 255, 1];
      for (const b of chain.reverse()) bg = over(b, bg);
      const s = getComputedStyle(e), c = G.rgba(e.ownerSVGElement ? s.fill : s.color); c[3] *= opacity;
      const a = lum(over(c, bg)), b = lum(bg);
      out.push({text: text.slice(0, 40), ratio: Math.round(100 * (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05)) / 100});
    }
    return {all: out.length, skipped, low: out.filter(x => x.ratio < 4.45).sort((a, b) => a.ratio - b.ratio)};
  };
  // Drawn lines that have ink in the part of their width given by [from, to]: the place of a gap in the data.
  G.lines = (from, to) => {
    const r = [];
    for (const p of document.querySelectorAll('svg path, svg polyline, svg line')) {
      if (!G.seen(p.ownerSVGElement) || p.closest('defs,button,a')) continue;
      const s = getComputedStyle(p); if ((s.stroke === 'none' || parseFloat(s.strokeWidth) === 0) && s.fill === 'none') continue;
      const L = p.getTotalLength(), pts = []; if (!L) continue;
      for (let i = 0; i <= 600; i++) { const q = p.getPointAtLength(L * i / 600); pts.push([q.x, q.y]); }
      const xs = pts.map(q => q[0]), ys = pts.map(q => q[1]);
      r.push({x0: Math.min(...xs), x1: Math.max(...xs), h: Math.max(...ys) - Math.min(...ys), xs, chart: (p.closest('[data-chart]') || {dataset: {}}).dataset.chart || '', svg: [...document.querySelectorAll('svg')].indexOf(p.ownerSVGElement)});
    }
    const by = {}; for (const l of r) (by[l.svg] = by[l.svg] || []).push(l);
    const out = [];
    for (const ls of Object.values(by)) {
      const curves = ls.filter(l => l.h > 1.5 && l.x1 - l.x0 > 1.5); if (!curves.length) continue;  // level and upright lines are axes, grids and ticks
      const x0 = Math.min(...curves.map(l => l.x0)), x1 = Math.max(...curves.map(l => l.x1)); if (x1 - x0 < 20) continue;
      out.push({width: Math.round(x1 - x0), curves: curves.length, inside: curves.reduce((n, l) => n + l.xs.filter(x => (x - x0) / (x1 - x0) > from && (x - x0) / (x1 - x0) < to).length, 0)});
    }
    return out;
  };
};

const VIEWS = ['overview', 'models', 'performance', 'projects', 'tools', 'log'];
(async () => {
  const browser = await chromium.launch();
  const context = await browser.newContext({viewport: {width: 1200, height: 900}});
  const page = await context.newPage();
  const net = [], errors = [];
  page.on('dialog', d => d.accept());
  page.on('pageerror', e => errors.push(String(e).slice(0, 300)));
  page.on('console', m => { if (m.type() === 'error') errors.push(m.text().slice(0, 300)); });
  page.on('response', async r => { const u = r.url(); if (u.includes('/api/') && !u.includes('/api/events') && !u.includes('/api/state')) { let body = ''; try { body = (await r.text()).slice(0, 4000000); } catch (e) { /* gone */ } net.push({method: r.request().method(), url: u.replace(/^https?:\/\/[^/]+/, ''), status: r.status(), body, sent: r.request().postData()}); } });
  await page.addInitScript(inPage);
  const K = {net, errors, page, context, view: null,
    async go(v) { K.view = v; await page.evaluate(h => { location.hash = '#' + h; }, v); await page.waitForTimeout(150); },
    // Open every folded section, so that what is inside is judged too.
    async unfold() { return page.evaluate(() => { const c = [...document.querySelectorAll('details:not([open])')].filter(e => window.__gym.seen(e)); c.forEach(e => { e.open = true; }); return c.length; }); },
    // The first visible control for an action, looked for in the open view and then in every other one.
    async find(act, ids, ms = 8000) {
      const end = Date.now() + ms, sel = `[data-act="${act}"]`;
      for (;;) {
        for (const v of [K.view, ...VIEWS.filter(x => x !== K.view)].filter(Boolean)) {
          if (v !== K.view) await K.go(v);
          for (let t = 0; t < 3; t++) {
            for (const h of await page.$$(sel)) {
              const ok = await h.evaluate((e, ids) => window.__gym.seen(e) && !e.disabled && (!ids || ids.includes(e.dataset.id)), ids).catch(() => false);
              if (ok) return h;
            }
            await page.waitForTimeout(120);
          }
        }
        if (Date.now() > end) {
          const have = await page.evaluate(() => [...document.querySelectorAll('[data-act]')].map(e => e.dataset.act + ':' + (e.dataset.id || '')).slice(0, 60));
          throw new Error(`no visible, enabled control data-act="${act}"${ids ? ' data-id=' + ids.join(' or ') : ''} in any view; the last view has ${have.join(', ')}`);
        }
      }
    },
    // The control, once it has stood at one place for half a second: the page takes no click on a button that has just moved.
    async still(act, ids, ms) {
      let was = null;
      for (let i = 0; i < 12; i++) {
        const h = await K.find(act, ids, ms); await h.scrollIntoViewIfNeeded().catch(() => {});
        const r = JSON.stringify(await h.boundingBox().catch(() => null));
        if (r !== 'null' && r === was) return h;
        was = r; await page.waitForTimeout(550);
      }
      return K.find(act, ids, ms);
    },
    // A press by mouse. The page redraws while data comes in, so an element that went away is looked up again.
    async press(act, ids, ms) { for (let i = 0; ; i++) { try { await (await K.still(act, ids, ms)).click({timeout: 3000}); return true; } catch (e) { if (i >= 3 || !/not attached|detached|Timeout/.test(String(e))) throw e; } } },
    async shown(act) { for (const h of await page.$$(`[data-act="${act}"]`)) if (await h.evaluate(e => window.__gym.seen(e)).catch(() => false)) return true; return false; },
    // Set an input: by data-field, else the first visible one whose label, name or placeholder matches.
    async field(name, like, value) {
      const h = await page.evaluateHandle(([n, re]) => { const all = [...document.querySelectorAll('input,select,textarea')].filter(e => window.__gym.seen(e) && !e.disabled); return all.find(e => e.dataset.field === n) || all.find(e => new RegExp(re, 'i').test(window.__gym.label(e))) || null; }, [name, like]);
      const e = h.asElement(); if (!e) return false;
      if (await e.evaluate(x => x.tagName === 'SELECT')) {
        const v = await e.evaluate((x, want) => { const o = [...x.options].find(o => o.value === want) || [...x.options].find(o => o.textContent.includes(want)); return o ? o.value : null; }, String(value));
        if (v === null) return false; await e.selectOption(v);
      } else await e.fill(String(value));
      return true;
    },
    // Give the page a State of our own (and a live history), fresh at every read, in place of the program's.
    async plant(state, live) {
      await K.unplant();
      K.planted = state;  // change this to change what the page is told, without letting it reach the program in between
      const now = () => ({...K.planted, time: Date.now() / 1000});
      await page.route('**/api/state*', r => r.fulfill({json: now()}));
      await page.route('**/api/events*', r => r.fulfill({contentType: 'text/event-stream', body: 'retry: 500\nevent: state\ndata: ' + JSON.stringify(now()) + '\n\n'}));
      if (live) await page.route('**/api/history*', r => r.request().url().includes('metric=') ? r.continue() : r.fulfill({json: {...live, now: Date.now() / 1000}}));
      const v = K.view || 'overview'; await page.reload(); await page.waitForTimeout(900); await K.go(v); await page.waitForTimeout(700);
    },
    async unplant() { await page.unrouteAll({behavior: 'ignoreErrors'}); },
    // Choose in a data-field that is a drop-down or a row of buttons, by a piece of its text.
    async choose(name, like) {
      const re = new RegExp(like, 'i');
      for (const h of await page.$$(`[data-field="${name}"], [data-field="${name}"] button, button[data-${name}]`)) {
        if (!await h.evaluate(e => window.__gym.seen(e))) continue;
        const t = await h.evaluate(e => e.tagName === 'SELECT' ? [...e.options].map(o => [o.value, o.textContent.trim()]) : e.tagName === 'BUTTON' || e.type === 'radio' ? (window.__gym.label(e) + ' ' + e.textContent).trim() : null);
        if (Array.isArray(t)) { const o = t.find(o => re.test(o[1])); if (o) { await h.selectOption(o[0]); return true; } } else if (t && re.test(t)) { await h.click(); return true; }
      }
      return false;
    },
    async tabTo(test, arg, max = 200) { for (let i = 0; i < max; i++) { await page.keyboard.press('Tab'); if (await page.evaluate(`((e, a) => !!e && !!(${test}))(document.activeElement, ${JSON.stringify(arg === undefined ? null : arg)})`)) return true; } return false; }};
  console.log(JSON.stringify({value: 'ready'}));
  let queue = Promise.resolve();
  require('readline').createInterface({input: process.stdin}).on('line', line => {
    queue = queue.then(async () => {
      const {code, arg} = JSON.parse(line);
      try { const v = await new AsyncFunction('page', 'K', 'arg', code)(page, K, arg); console.log(JSON.stringify({value: v === undefined ? null : v})); } catch (e) { console.log(JSON.stringify({error: String(e && e.message || e).slice(0, 900)})); }
    });
  }).on('close', () => queue.then(() => browser.close()).then(() => process.exit(0)));
})().catch(e => { console.log(JSON.stringify({error: String(e).slice(0, 900)})); process.exit(1); });
