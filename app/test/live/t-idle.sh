#!/bin/bash
# Does the engine fall asleep by itself while the app is open?
S=$(cd "$(dirname "$0")" && pwd); js() { $S/app.sh js "$1"; echo; }; now() { python3 -c 'import time;print(int(time.time()))'; }; up() { pgrep -f "^$S/appbin/coble daemon" >/dev/null; }
sleeps() { t=$(now); for i in $(seq 120); do up || { echo "PASS asleep after $(($(now)-t)) s"; return; }; sleep .5; done; echo "FAIL still awake after 60 s"; }
C=$S/apphome/config.json; cp $C $C.keep; trap 'mv $C.keep $C; COBLE_HOME=$S/apphome $S/appbin/coble down; $S/app.sh stop' EXIT
COBLE_HOME=$S/apphome $S/appbin/coble down; sed -i "" 's/"idle_secs": *[0-9]*/"idle_secs":5/' $C; $S/app.sh stop; $S/app.sh start
$S/d.sh ps -q | while read c; do $S/d.sh stop -t 1 $c >/dev/null; done; js "$(cat $S/steps.js); return 1" >/dev/null
for p in containers activity pods images; do
  $S/d.sh ps -q >/dev/null; js "document.querySelector('[data-page=$p]').click(); await until(()=>document.body.dataset.engine==='running'); return '== window open on $p'"; sleeps
  js 'await until(()=>document.body.dataset.engine==="asleep"); const m=document.querySelector("main").innerText.replace(/\n+/g," / "); return "the page says: "+m.slice(0,90)+", "+ok()'
done
echo "== a running container keeps it awake"; $S/d.sh start api >/dev/null; js 'document.querySelector("[data-page=containers]").click(); return 1' >/dev/null; sleep 16; up && echo "PASS awake after 16 s" || echo "FAIL asleep"
$S/d.sh stop -t 1 api >/dev/null
echo "== window closed"; echo -n close | nc -U $S/apphome/app-probe.sock >/dev/null; $S/d.sh ps -q >/dev/null; sleeps
