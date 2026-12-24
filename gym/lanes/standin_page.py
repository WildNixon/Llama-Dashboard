"""The stand-in's page, for G6's selftest only: the user's own design (index.html) with the contract's hooks, plus plain
versions of what the design does not have (projects, tools, stored charts, compare). Its inline styles are set by script,
because the page's security policy allows none."""
import os
import re

DESIGN = os.path.join(os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))), "index.html")
ACTS = {"apply": "profile-apply", "check": "profile-check", "edit": "settings-open", "edit-save": "settings-save", "edit-reset": "settings-reset", "stop-port": "watched-stop", "hide-advice": "advice-hide"}

BAR = '<div id="xallow"></div><div id="xask" hidden><span id="xasktext"></span> <button data-act="confirm">Go ahead</button> <button data-act="cancel">Leave it</button></div>'
VIEWS = '''<div id="view-projects" class="view" hidden><h2>Projects</h2><div id="xlease"></div><div id="xprofiles"></div><p id="xcheck"></p></div>
<div id="view-tools" class="view" hidden><h2>Tools</h2><label>Model <select data-field="model"></select></label><label>Prompt <textarea data-field="prompt"></textarea></label><button data-act="probe">Probe</button>
<button data-act="fit">Will it fit</button><label>Profile <select data-field="profile"></select></label><button data-act="bench-start">Speed test</button><button data-act="bench-cancel">Cancel test</button><pre id="xout"></pre></div>'''
STORED = '''<div class="card"><label>Time range <select data-field="range"><option value="900">15 minutes</option><option value="21600">6 hours</option><option value="86400">24 hours</option></select></label><div id="xchart"></div>
<label>First run <select data-field="a"></select></label><label>Second run <select data-field="b"></select></label><button data-act="compare">Compare</button><div id="xcmp"></div></div>'''
SCRIPT = r'''
new MutationObserver(ms=>{for(const m of ms)for(const e of m.addedNodes)if(e.querySelectorAll)for(const x of [e,...e.querySelectorAll('[data-style]')])if(x.dataset&&x.dataset.style)x.style.cssText=x.dataset.style}).observe(document.body,{childList:true,subtree:true});
for(const x of document.querySelectorAll('[data-style]'))x.style.cssText=x.dataset.style;
let xagain=null;const xlast={},xplace={},xmeans={},xflip={};
// When a button's meaning flips (Start and Stop, Load and Unload): the pause of 700 ms counts from there.
function xmeaning(){const now={};for(const b of document.querySelectorAll('[data-act=start],[data-act=stop],[data-act=load],[data-act=unload]'))if(b.getClientRects().length&&!b.disabled){const k=b.dataset.id||'server';now[k]=(now[k]||'')+b.dataset.act}
 for(const k in now){if(xmeans[k]&&xmeans[k]!==now[k])xflip[k]=Date.now();xmeans[k]=now[k]}}
setInterval(()=>{for(const b of document.querySelectorAll('[data-act][data-id]')){const k=b.dataset.act+b.dataset.id,r=b.getBoundingClientRect(),y=Math.round(r.top+scrollY);if(!r.width)continue;const p=xplace[k];if(!p||p.y!==y)xplace[k]={y,t:p?Date.now():0}}},20);
if(!SLIDEBUG)document.addEventListener('click',e=>{const b=e.target.closest('[data-act][data-id]');if(!b)return;const p=xplace[b.dataset.act+b.dataset.id],y=Math.round(b.getBoundingClientRect().top+scrollY);if(p&&(p.y!==y||Date.now()-p.t<400)){e.stopImmediatePropagation();e.preventDefault()}},true);

if(!DOUBLEBUG)document.addEventListener('click',e=>{const b=e.target.closest('button');if(!b||!['start','stop','load','unload'].includes(b.dataset.act))return;const t=Date.now(),k=b.dataset.id||'server';if(t-(xlast[k]||0)<900||t-(xflip[k]||0)<700){e.stopImmediatePropagation();e.preventDefault()}else xlast[k]=t},true);
const xq=s=>document.querySelector(s);
const xpost=post;post=async function(path,body){const r=await fetch(path,{method:'POST',headers:{'Content-Type':'application/json','X-Llama-Dash':'1'},body:JSON.stringify(body||{})}),j=await r.json();
 if(r.status===409&&j.needs_confirm){xagain=()=>act('x','/'+path.slice(1),{...body,confirm:j.holder});xq('#xasktext').textContent=j.error;xq('#xask').hidden=false;return{ok:true,note:'Waiting for your answer'}}return j};
const xb=(a,id,t)=>`<button data-act="${a}" data-id="${esc(id)}">${t}</button> `;
function xopts(sel,v){const h=v.map(([a,b])=>`<option value="${esc(a)}">${esc(b)}</option>`).join('');if(sel.__h!==h){const o=sel.value;sel.__h=h;sel.innerHTML=h;if(o&&!v.some(x=>String(x[0])===o)&&!CHOICEBUG)sel.add(new Option(o+' (missing)',o));if([...sel.options].some(x=>x.value===o))sel.value=o}}
const xrender=render;render=function(){xrender();xmeaning();if(!state||!state.ready)return;const L=[...(state.lease.holder?[state.lease.holder]:[]),...state.lease.queue];
 setHTML(xq('#xallow'),L.filter(x=>x.status==='needs_allow').map(x=>`<div class="row">${esc(x.project)} asks for the card ${xb('allow',x.id,'Allow')}${xb('deny',x.id,'Deny')}</div>`).join(''));
 setHTML(xq('#xlease'),L.map(x=>`<div class="row">${esc(x.project)} ${x.status} ${xb('release',x.id,'Release')}</div>`).join(''));
 setHTML(xq('#xprofiles'),state.profile.names.map(p=>{const i=p.project+'/'+p.name;return `<div class="row">${esc(i)} ${xb('profile-apply',i,'Set up')}${xb('profile-check',i,'Check')}</div>`}).join(''));
 setHTML(xq('#xlimit'),state.models.filter(m=>m.speed).map(m=>`<p>${esc(m.id)}: ${Math.round(m.speed.percent)}% of the speed limit</p>`).join(''));
 xopts(xq('[data-field=model]'),state.models.map(m=>[m.id,m.id]));xopts(xq('[data-field=profile]'),state.profile.names.filter(p=>p.project!=='default').map(p=>[p.project+'/'+p.name,p.project+'/'+p.name]))};
async function xstored(){const live=xq('[data-field=range]').value==='900',r=(await(await fetch('/api/runs')).json()).runs.map(x=>[x.id,'Run '+x.id]);xopts(xq('[data-field=a]'),r);xopts(xq('[data-field=b]'),r);
 xq('#chart').hidden=!live;if(live){xq('#xchart').innerHTML='';return}const now=Date.now()/1000,h=await(await fetch(`/api/history?metric=tps&from=${now-86400}&to=${now}&points=60`)).json();let o='';for(const s of h.series){const M=Math.max(1,...s.points.map(p=>p.v||0));let d='',pen=false;
 s.points.forEach((p,i)=>{if(p.v==null){if(!GAPBUG)pen=false;return}d+=(pen?'L':'M')+(5+i*290/Math.max(1,s.points.length-1)).toFixed(1)+' '+(95-90*p.v/M).toFixed(1)+' ';pen=true});o+=`<path d="${d}" fill="none" stroke="#0050c0" stroke-width="2"/>`}
 xq('#xchart').innerHTML=`<svg viewBox="0 0 300 100" role="img" aria-label="Stored speed">${o}</svg>`}
xq('[data-field=range]').addEventListener('change',xstored);
const xshow=showTab;showTab=function(t){t={now:'overview',calls:'performance',history:'performance'}[t]||t;xshow(t);if(t==='performance')xstored()};
const xrun={load:i=>act('m:'+i,'/api/models/load',{model:i}),unload:i=>act('m:'+i,'/api/models/unload',{model:i}),'profile-apply':i=>act('profile','/api/profile/apply',{name:i}),allow:i=>act('l','/api/lease/allow',{id:i}),deny:i=>act('l','/api/lease/deny',{id:i}),release:i=>act('l','/api/lease/release',{id:i}),
 'profile-check':async i=>{const r=await(await fetch('/api/profile/ready?name='+encodeURIComponent(i))).json();xq('#xcheck').textContent=r.ready?'Ready':'Not ready: '+r.problems.join(' ')},
 confirm:()=>{xq('#xask').hidden=true;return xagain&&xagain()},cancel:()=>{xq('#xask').hidden=true;xagain=null},
 fit:async()=>{const r=await post('/api/fit',{model:xq('[data-field=model]').value});xq('#xout').textContent=r.verdict+' '+r.total_mib+' MiB'},
 probe:async()=>{const r=await post('/api/probe',{model:xq('[data-field=model]').value,prompt:xq('[data-field=prompt]').value,n_predict:8});xq('#xout').textContent=r.ok?r.text:r.error},
 'bench-start':()=>{const[p,f]=xq('[data-field=profile]').value.split('/');return act('b','/api/bench/start',{project:p,profile:f,model:xq('[data-field=model]').value})},'bench-cancel':()=>act('b','/api/bench/cancel'),
 compare:async()=>{const r=await(await fetch(`/api/runs/compare?a=${xq('[data-field=a]').value}&b=${xq('[data-field=b]').value}`)).json();xq('#xcmp').innerHTML=r.rows.map(x=>`<div>${esc(x.label)}: ${x.a} and ${x.b}</div>`).join('')}};
document.addEventListener('click',e=>{const b=e.target.closest('[data-act]');if(b&&b.dataset.act!==DEADBUG&&xrun[b.dataset.act]&&(b.dataset.id||!['load','unload','profile-apply','profile-check'].includes(b.dataset.act)))xrun[b.dataset.act](b.dataset.id)});
'''


def page(bugs):
    """(html, script, css)"""
    with open(DESIGN, encoding="utf-8") as fh:
        t = fh.read()
    for a, b in ACTS.items():
        t = t.replace('data-act="%s"' % a, 'data-act="%s"' % b).replace('a === "%s"' % a, 'a === "%s"' % b)
    t = t.replace(' style="', ' data-style="').replace('data-act="${un ? "unload" : "load"}"', 'data-act="${un ? "unload" : "load"}" data-id="${id}"')
    t = re.sub(r'(data-act="(?:unload|settings-open)") data-model="(\$\{[^}]+\}|\*)"', r'\1 data-id="\2" data-model="\2"', t)
    t = t.replace('data-act="watched-stop" data-port="${w.port}"', 'data-act="watched-stop" data-id="${w.port}" data-port="${w.port}"')
    t = t.replace('<button class="primary" data-tab="models"', '<button class="primary" data-act="advice-open" data-tab="models"')
    for a, b in (("model-q", "model-search"), ("log-q", "log-search"), ("ed-ctx", "ctx")):
        t = t.replace('<input id="%s"' % a, '<input data-field="%s" id="%s"' % (b, a))
    # the design picks slots by chips; the contract also wants an input
    t = t.replace('<div id="ed-slot-chips"', '<label>Slots <input data-field="slots" id="xslots"></label><div id="ed-slot-chips"')
    t = t.replace('$("ed-ctx").addEventListener("keydown"', '$("xslots").addEventListener("input", () => { const v = $("xslots").value; if(draft){ draft.slots = v === "auto" || !v ? null : Number(v); renderEditor(); } });\n$("ed-ctx").addEventListener("keydown"')
    t = t.replace('$("ed-ctx").value = draft.ctx;', '{ $("ed-ctx").value = draft.ctx; } if(resetInput || document.activeElement !== $("xslots")) $("xslots").value = draft.slots || "auto";')
    t = t.replace('["overview","models","performance","log"]', '["overview","models","performance","projects","tools","log"]')
    t = t.replace('<button data-tab="log">Log</button>', '<button data-tab="projects">Projects</button>\n<button data-tab="tools">Tools</button>\n<button data-tab="log">Log</button>', 1)
    t = t.replace('<main class="wrap">', '<main class="wrap">' + BAR).replace('<section id="kpis"', '<div id="xlimit"></div><section id="kpis"', 1).replace('<!-- ================================= Log', VIEWS + '<!-- ================================= Log', 1)
    t = t.replace('<div id="perf-body" class="view">', STORED + '<div id="perf-body" class="view">', 1)
    for f in ("prompt_tokens", "out_tokens"):
        t = t.replace("${n(c.%s)}" % f, "${c.tokens_known === false ? 'not known' : n(c.%s)}" % f)
    t = t.replace('window.addEventListener("hashchange"', SCRIPT + '\nwindow.addEventListener("hashchange"')
    t = t.replace("if(m && m.size) return {mib: m.size / 1048576, exact: false};", "if(m && m.size) return {mib: m.size / 1048576 + (ctx || 0) * (slots || 1) / 32 + 100, exact: true};")
    for a in ("profile-apply", "profile-check"):
        t = t.replace('else if(a === "%s")' % a, 'else if(a === "%s" && !d.id)' % a)
    # the three answers of docs/DESIGN.md, in the design's own panel
    t = t.replace("const mine = m.status", "const mem = state.models.filter(x => x.status === 'loaded' && x.id !== selected && x.vram_dedicated_mib), ours = mem.reduce((a, x) => a + x.vram_dedicated_mib, 0); const mine = m.vram_dedicated_mib ? m.vram_dedicated_mib : m.status", 1)
    i, j = t.index("${over ? `Does not fit: about"), t.index("to spare.`}") + len("to spare.`}")
    t = t[:i] + "${over && need.mib > free + ours ? `Does not fit: about ${gb(need.mib - free - ours)} GB short, even with nothing else loaded.` : over ? `Fits by itself, but not beside ${esc(mem.map(x => x.id).join(' and '))}, which is loaded now: about ${gb(need.mib - free)} GB short.` : free - need.mib < 600 ? `Fits, but only just: ${gb(free - need.mib)} GB to spare.` : `Fits, with ${gb(free - need.mib)} GB to spare.`}" + t[j:]
    if "wrong_bar" in bugs:
        t = t.replace("fresh = Math.max(0, s.ctx_used - cached - out)", "fresh = s.ctx_used")
    if "deaf_search" in bugs:
        t = t.replace("&& (!q || m.id.toLowerCase().includes(q)))", ")")
    if "always_fits" in bugs:
        t = t.replace("over = need.mib > free", "over = false")
    if "log_all" in bugs:
        t = t.replace('logFilter === "all" ||', "true ||")
    if "kpi_zero" in bugs:
        t = t.replace("a + (m.stats.deferred || 0)", "a")
    if "choice_moves" not in bugs:
        t = t.replace('  if(selected !== "*" && !state.models.some(m => m.id === selected)){', """  if(selected && selected !== "*" && !state.models.some(m => m.id === selected)){
    setText($("ed-name"), selected + " is missing from the list right now"); $("ed-save").disabled = true; return; }
  if(selected !== "*" && !state.models.some(m => m.id === selected)){""", 1)
    t = t.replace("SLIDEBUG", "true" if "slippery" in bugs else "false").replace("DOUBLEBUG", "true" if "double_click" in bugs else "false").replace("CHOICEBUG", "true" if "choice_moves" in bugs else "false")
    t = t.replace("GAPBUG", "true" if "line_over_gap" in bugs else "false").replace("DEADBUG", "'release'" if "dead_button" in bugs else "''")
    a, b, c, d = t.index("<style>"), t.index("</style>"), t.index("<script>"), t.index("</script>")
    css = t[a + 7:b] + "pre{white-space:pre-wrap}#log{white-space:pre-wrap}select,input,textarea{max-width:100%}.scroll{max-width:100%}button{max-width:100%;white-space:normal!important;overflow-wrap:anywhere;height:auto!important;min-height:34px}"
    css += "#kpis .dim{color:#777!important;opacity:.5}" if "low_contrast" in bugs else "#view-tools::after{content:'';display:block;width:900px;height:1px}" if "wide" in bugs else ""
    css += ":focus-visible{outline:none!important}" if "no_focus" in bugs else ""
    return t[:a] + '<link rel="stylesheet" href="/page.css">' + t[b + 8:c] + '<script src="/page.js"></script>' + t[d + 9:], t[c + 8:d], css
