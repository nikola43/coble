#!/bin/bash
# Filter, times and a flood of logs. Says how smooth the page stays.
S=$(cd "$(dirname "$0")" && pwd); d() { $S/d.sh "$@"; }; js() { $S/app.sh js "$1"; echo; }
d start harbour api >/dev/null; $S/app.sh stop; $S/app.sh start
d rm -f flood >/dev/null 2>&1; d run -d --name flood alpine:3.25 sh -c 'sleep 3; i=0; yes "a line of a very chatty program, 0123456789 abcdefghij" | head -n 3000000; echo the-end' >/dev/null
js "$(cat $S/steps.js); await nav('containers'); await until(()=>row('flood')); row('flood').click(); await tab('Logs'); return ok()"
js 'const gaps=[]; let last=performance.now(), go=true; (function f(){ const t=performance.now(); gaps.push(t-last); last=t; if(go) requestAnimationFrame(f); })(); await wait(8000); go=false; gaps.sort((a,b)=>a-b); const n=document.querySelectorAll(".lines > *").length; return `frames ${gaps.length} in 8 s, typical gap ${gaps[gaps.length>>1].toFixed(0)} ms, worst ${gaps.at(-1).toFixed(0)} ms, lines kept ${n}`'
ps -o %cpu,rss,command -p $(pgrep -f "CobleTest.app/Contents/MacOS/coble-app") | cut -c1-60
js 'const t=performance.now(); await tab("Info"); return "leaving the tab took "+Math.round(performance.now()-t-500)+" ms, "+ok()'
d rm -f flood >/dev/null
js 'row("web").click(); await tab("Logs"); await wait(500); const count=()=>[...document.querySelectorAll(".lines > *")].filter(l=>!l.hidden).length; const all=count(); const f=document.querySelector(".log input"); f.value="GET"; f.dispatchEvent(new Event("input")); const some=count(); f.value="zzzz"; f.dispatchEvent(new Event("input")); const none=count(); f.value=""; f.dispatchEvent(new Event("input")); [...document.querySelectorAll(".tools button")].find(b=>b.textContent==="Times").click(); await wait(700); return `lines ${all}, with GET ${some}, with zzzz ${none}, with times: ${document.querySelector(".lines > *")?.textContent.slice(0,60)}, `+ok()'
d rm -f flood >/dev/null; $S/app.sh stop
