#!/bin/bash
# Sleeping and waking while docker.sock stays connectable, as under launchd.
S=$(cd "$(dirname "$0")" && pwd); js() { $S/app.sh js "$1"; echo; }; awake() { [ -S $S/apphome/vm.sock ] && curl -s -m 1 --unix-socket $S/apphome/vm.sock http://x/_ping 2>/dev/null | grep -q OK && echo awake || echo asleep; }
$S/d.sh start harbour api harbour-shop-worker-1 harbour-shop-web-1 >/dev/null; $S/app.sh stop; $S/app.sh start; js "$(cat $S/steps.js); return ok()" >/dev/null
STOP='document.querySelector("[aria-label=\"Stop Engine\"]").click(); await until(()=>document.querySelector("dialog")); submit(); await until(()=>document.body.dataset.engine==="asleep",25000);'
WATCH='const seen=new Set(); const h=setInterval(()=>seen.add(document.body.dataset.engine),20); await wait(5000); clearInterval(h);'
echo "== stop while a container is still stopping (it ignores the first signal)"
js "await nav('containers'); await until(()=>row('worker')); row('worker').querySelector('[data-action=square]').click(); await wait(700); $STOP $WATCH return 'afterwards: '+[...seen].join(',')+'; messages: '+(document.getElementById('toasts').innerText.replace(/\n+/g,' ')||'none')"; echo "engine: $(awake), daemon still waits: $(pgrep -f 'appbin/coble daemon' >/dev/null && echo yes || echo no)"
echo "== every page while it sleeps: does looking wake it?"
js 'for (const b of document.querySelectorAll("[data-page]")) { b.click(); await wait(350); } return document.body.dataset.engine+", "+ok()'; echo "engine: $(awake)"
echo "== a docker command in a terminal wakes it"
js 'await nav("containers"); window.t0=Date.now(); window.seenAt=0; const h=setInterval(()=>{ if(document.querySelector(".row")){ window.seenAt=Date.now(); clearInterval(h);} },5); return document.querySelector("main").innerText.replace(/\n+/g," / ").slice(0,160)'
a=$(python3 -c 'import time;print(int(time.time()*1000))'); $S/d.sh ps -q >/dev/null; b=$(python3 -c 'import time;print(int(time.time()*1000))'); js "await until(()=>window.seenAt); return 'docker answered after '+($b-$a)+' ms, list in the app after '+(seenAt-$a)+' ms, '+ok()"
echo "== stop and start from the app"
js "$STOP const t=performance.now(); document.querySelector('[aria-label=\"Start Engine\"]').click(); await until(()=>document.body.dataset.engine==='running',20000); const r=performance.now()-t; await until(()=>document.querySelector('.row')); return 'running after '+Math.round(r)+' ms, list after '+Math.round(performance.now()-t)+' ms, '+ok()"; echo "engine: $(awake)"
$S/app.sh stop
