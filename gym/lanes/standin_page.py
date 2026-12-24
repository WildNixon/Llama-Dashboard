"""The stand-in's page, for G6's selftest only: plain HTML with the hooks the contract names."""

PAGE = r"""<!DOCTYPE html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width"><title>stand-in</title><style>
body{font:15px sans-serif;margin:8px;color:#222;background:#fff}button,input,select,textarea{font:inherit;max-width:100%;color:#222;background:#fff;border:1px solid #666}
button:focus-visible,a:focus-visible,input:focus-visible,select:focus-visible,textarea:focus-visible{outline:3px solid #0050c0}a{color:#0040a0;margin-right:8px}
section{display:none}section.on{display:block}.row{margin:6px 0;overflow-wrap:anywhere}svg{max-width:100%}/*BUGCSS*/</style></head><body>
<nav><a href="#now">Now</a><a href="#projects">Projects</a><a href="#calls">Calls</a><a href="#history">History</a><a href="#tools">Tools</a></nav><p id="msg" role="status"></p>
<div id="ask" hidden><span id="asktext"></span> <button data-act="confirm">Go ahead</button> <button data-act="cancel">Leave it</button></div>
<section id="v-now"><p id="srv"></p><button data-act="start">Start</button> <button data-act="stop">Stop</button> <button data-act="unload-all">Unload all</button> <button data-act="rescan">Rescan</button><div id="models"></div><div id="watched"></div><div id="set" hidden>
<label>Context <input data-field="ctx" type="number"></label> <label>Slots <input data-field="slots"></label> <button data-act="settings-save">Save</button></div></section>
<section id="v-projects"><div id="lease"></div><div id="profiles"></div><p id="check"></p></section>
<section id="v-calls"><div id="calls"></div></section>
<section id="v-history"><div data-chart="tps" id="chart"></div><label>First run <select data-field="a"></select></label> <label>Second run <select data-field="b"></select></label> <button data-act="compare">Compare</button><div id="cmp"></div></section>
<section id="v-tools"><label>Model <select data-field="model"></select></label><label>Prompt <textarea data-field="prompt"></textarea></label><button data-act="probe">Probe</button><button data-act="fit">Will it fit</button><label>Profile <select data-field="profile"></select></label><button data-act="bench-start">Speed test</button><button data-act="bench-cancel">Cancel test</button><pre id="out" style="white-space:pre-wrap"></pre></section>
<script>
const $=s=>document.querySelector(s),esc=s=>String(s).replace(/[&<>"]/g,c=>'&#'+c.charCodeAt(0)+';');let S=null,setId=null,again=null;
async function post(p,b){const r=await fetch(p,{method:'POST',headers:{'X-Llama-Dash':'1','Content-Type':'application/json'},body:JSON.stringify(b||{})});const j=await r.json();
 if(r.status==409&&j.needs_confirm){again=()=>post(p,{...b,confirm:true});$('#asktext').textContent=j.error;$('#ask').hidden=false}else $('#msg').textContent=j.ok===false?j.error:'Done';refresh();return j}
const btn=(a,id,t)=>`<button data-act="${a}" data-id="${esc(id)}">${t}</button> `;
function put(el,h){if(el.dataset.h!==h){const f=document.activeElement,k=f&&el.contains(f)&&[f.dataset.act,f.dataset.id];el.dataset.h=h;el.innerHTML=h;if(k){const n=[...el.querySelectorAll('[data-act]')].find(x=>x.dataset.act==k[0]&&x.dataset.id==k[1]);n&&n.focus()}}}
function opts(sel,v){const h=v.map(([a,b])=>`<option value="${esc(a)}">${esc(b)}</option>`).join('');if(sel.dataset.h!==h){sel.dataset.h=h;const o=sel.value;sel.innerHTML=h;if(o)sel.value=o}}
function draw(s){S=s;$('#srv').textContent='Server '+s.server.phase;
 put($('#models'),s.models.map(m=>`<div class="row">${esc(m.id)} ${m.status} ${m.speed?Math.round(m.speed.percent)+'% of the speed limit':''} ${btn('load',m.id,'Load')}${btn('unload',m.id,'Unload')}${btn('settings-open',m.id,'Settings')}</div>`).join(''));
 put($('#watched'),s.watched.map(w=>`<div class="row">Port ${w.port} ${w.up?'up':'off'} ${w.up?btn('watched-stop',w.port,'Stop it'):''}</div>`).join(''));
 const L=[...(s.lease.holder?[s.lease.holder]:[]),...s.lease.queue];
 put($('#lease'),L.map(x=>`<div class="row">${esc(x.project)} ${x.status} ${x.status=='needs_allow'?btn('allow',x.id,'Allow')+btn('deny',x.id,'Deny'):''}${btn('release',x.id,'Release')}</div>`).join(''));
 put($('#profiles'),s.profile.names.map(p=>{const i=p.project=='default'?p.name:p.project+'/'+p.name;return `<div class="row">${esc(i)} ${btn('profile-apply',i,'Set up')}${btn('profile-check',i,'Check')}</div>`}).join(''));
 put($('#calls'),s.calls.slice().reverse().map(c=>`<div class="row">${esc(c.model)} ${c.status} ${c.tokens_known?c.out_tokens:'not known'}</div>`).join(''));
 opts($('[data-field=model]'),s.models.map(m=>[m.id,m.id]));opts($('[data-field=profile]'),s.profile.names.filter(p=>p.project!='default').map(p=>[p.project+'/'+p.name,p.project+'/'+p.name]))}
async function refresh(){draw(await(await fetch('/api/state')).json())}
async function hist(){const h=await(await fetch('/api/history?metric=tps&points=60')).json();let o='';for(const s of h.series){const v=s.points.map(p=>p.v).filter(x=>x!=null),M=Math.max(...v,1);let d='',pen=false;
 s.points.forEach((p,i)=>{if(p.v==null){if(!GAPBUG)pen=false;return}d+=(pen?'L':'M')+(5+i*290/Math.max(1,s.points.length-1)).toFixed(1)+' '+(95-90*p.v/M).toFixed(1)+' ';pen=true});o+=`<path d="${d}" fill="none" stroke="#0050c0" stroke-width="2" stroke-linecap="round"/>`}
 $('#chart').innerHTML=`<svg viewBox="0 0 300 100" role="img" aria-label="Speed">${o}</svg>`;
 const r=(await(await fetch('/api/runs')).json()).runs.map(x=>[x.id,'Run '+x.id]);opts($('[data-field=a]'),r);opts($('[data-field=b]'),r)}
function view(){const v=(location.hash||'#now').slice(1);document.querySelectorAll('section').forEach(x=>x.classList.toggle('on',x.id=='v-'+v));if(v=='history')hist()}
addEventListener('hashchange',view);view();
const A={start:()=>post('/api/server/start'),stop:()=>post('/api/server/stop'),load:i=>post('/api/models/load',{model:i}),unload:i=>post('/api/models/unload',{model:i}),'unload-all':()=>post('/api/models/unload-all'),rescan:()=>post('/api/models/rescan'),
 'settings-open':i=>{setId=i;const m=S.models.find(m=>m.id==i);$('#set').hidden=false;$('[data-field=ctx]').value=m.ctx;$('[data-field=slots]').value=m.slots_conf||'auto'},
 'settings-save':()=>{const s=$('[data-field=slots]').value;return post('/api/models/settings',{model:setId,ctx:+$('[data-field=ctx]').value,slots:s=='auto'?s:+s})},
 'profile-apply':i=>post('/api/profile/apply',{name:i}),'profile-check':async i=>{const r=await(await fetch('/api/profile/ready?name='+encodeURIComponent(i))).json();$('#check').textContent=r.ready?'Ready':'Not ready: '+r.problems.join(' ')},
 'watched-stop':i=>post('/api/watched/stop',{port:+i}),allow:i=>post('/api/lease/allow',{id:i}),deny:i=>post('/api/lease/deny',{id:i}),release:i=>post('/api/lease/release',{id:i}),cancel:()=>{$('#ask').hidden=true;again=null},confirm:()=>{$('#ask').hidden=true;return again&&again()},
 fit:async()=>{const r=await post('/api/fit',{model:$('[data-field=model]').value});$('#out').textContent=r.verdict+' '+r.total_mib+' MiB'},
 probe:async()=>{const r=await post('/api/probe',{model:$('[data-field=model]').value,prompt:$('[data-field=prompt]').value,n_predict:8});$('#out').textContent=r.ok?r.text:r.error},
 'bench-start':()=>{const[p,f]=$('[data-field=profile]').value.split('/');return post('/api/bench/start',{project:p,profile:f,model:$('[data-field=model]').value})},'bench-cancel':()=>post('/api/bench/cancel'),
 compare:async()=>{const r=await(await fetch(`/api/runs/compare?a=${$('[data-field=a]').value}&b=${$('[data-field=b]').value}`)).json();$('#cmp').innerHTML=r.rows.map(x=>`<div>${esc(x.label)}: ${x.a} and ${x.b}</div>`).join('')}};
document.addEventListener('click',e=>{const b=e.target.closest('[data-act]');if(b&&A[b.dataset.act]&&b.dataset.act!==DEADBUG)A[b.dataset.act](b.dataset.id)});
const es=new EventSource('/api/events');es.addEventListener('state',e=>draw(JSON.parse(e.data)));refresh();
</script></body></html>"""


def page(bugs):
    css = ".row{color:#aaa}" if "low_contrast" in bugs else "#v-now::after{content:'';display:block;width:900px;height:1px}" if "wide" in bugs else ""
    if "no_focus" in bugs:
        css = "button:focus-visible{outline:none}"
    out = PAGE.replace("/*BUGCSS*/", css).replace("GAPBUG", "true" if "line_over_gap" in bugs else "false").replace("DEADBUG", "'unload'" if "dead_button" in bugs else "''")
    a, b = out.index("<style>"), out.index("</style>")
    c, d = out.index("<script>"), out.index("</script>")
    head = out[:a] + '<link rel="stylesheet" href="/page.css"><link rel="icon" href="data:,">' + out[b + 8:c] + '<script src="/page.js"></script>' + out[d + 9:]
    return head.replace('<link rel="icon" href="data:,">', "").replace(' style="white-space:pre-wrap"', ""), out[c + 8:d], out[a + 7:b] + "pre{white-space:pre-wrap}"
