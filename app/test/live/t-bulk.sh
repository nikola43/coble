#!/bin/bash
# Deleting many things at once, hidden project members, focus, shells, engine state.
S=$(cd "$(dirname "$0")" && pwd); d() { $S/d.sh "$@"; }; js() { $S/app.sh js "$1"; echo; }
d pull -q hello-world >/dev/null; d tag hello-world junk:1; d tag hello-world junk:2; d volume create junk-a >/dev/null; d volume create junk-b >/dev/null
d start harbour api harbour-shop-worker-1 >/dev/null
$S/app.sh stop; $S/app.sh start; js "$(cat $S/steps.js); return ok()"
MENU='document.querySelector(".pill").click(); await wait(80); [...document.querySelectorAll(".menu button")].find(b=>/Delete All Unused/.test(b.textContent)).click(); await wait(80);'
echo "== volumes: one comes into use while the question is open"
js "await nav('volumes'); await until(()=>row('junk-a')&&row('junk-b')); $MENU return document.querySelector('dialog').innerText.replace(/\n+/g,' | ')"
d run -d --name holder -v junk-a:/x alpine:3.25 sleep 1000 >/dev/null
js 'await wait(900); submit(); await gone(); await wait(500); return "junk-a kept "+!!row("junk-a")+", junk-b gone "+!row("junk-b")+", "+ok()'; d volume ls -q | grep junk
echo "== images: the same"
js "await nav('images'); await until(()=>document.querySelector('.row')); $MENU return document.querySelector('dialog').innerText.replace(/\n+/g,' | ')"
d create --name held junk:1 >/dev/null
js 'await wait(900); submit(); await gone(); await wait(500); return ok()+", left: "+[...document.querySelectorAll(".row .name")].map(n=>n.textContent).join(", ")'; d images --format '{{.Repository}}:{{.Tag}}' | sort | tr '\n' ' '; echo; d rm -f held holder >/dev/null
echo "== an image with several names is deleted without force"
js 'await until(()=>[...document.querySelectorAll(".row")].some(r=>/and 2 more/.test(r.textContent)&&!r.querySelector("[data-action=trash-2]").disabled)); [...document.querySelectorAll(".row")].find(r=>/and 2 more/.test(r.textContent)).querySelector("[data-action=trash-2]").click(); await wait(80); submit(); await gone(); await wait(400); return "gone "+![...document.querySelectorAll(".row")].some(r=>/hello|junk/.test(r.textContent))+", "+ok()'
echo "== a project with a stopped container that the list hides"
d run -d --name j1 --label com.docker.compose.project=junk alpine:3.25 sleep 1000 >/dev/null; d create --name j2 --label com.docker.compose.project=junk alpine:3.25 true >/dev/null
js 'await nav("containers"); await until(()=>row("junk")); const flip=async()=>{document.querySelector(".pill").click(); await wait(80); [...document.querySelectorAll(".menu button")].find(b=>/Show stopped/.test(b.textContent)).click(); await wait(500);}; await flip(); const seen=!!row("j2"); row("junk").focus(); row("junk").dispatchEvent(new KeyboardEvent("keydown",{key:"Backspace",bubbles:true})); await until(()=>document.querySelector("dialog")); const q=document.querySelector("dialog").innerText.replace(/\n+/g," | "); submit(); await gone(); await flip(); return "hidden one visible: "+seen+"\n"+q+"\n"+ok()'; d ps -a --format '{{.Names}}' | grep -c '^j[12]$'
echo "== focus and selection survive events"
js 'row("api").click(); await wait(600); document.activeElement.blur(); const dd=document.querySelector(".info dd"); getSelection().selectAllChildren(dd); document.querySelectorAll("[role=tab]")[0].focus(); window.kept=[document.activeElement, getSelection().toString()]; return "selected: "+kept[1]'
d run --rm alpine:3.25 true; js 'await wait(700); return "same tab focused "+(document.activeElement===kept[0])+", text still selected "+(getSelection().toString()===kept[1])+", "+ok()'
echo "== walking along the tabs with arrow keys, and no second shell"
js 'const key=(k)=>document.activeElement.dispatchEvent(new KeyboardEvent("keydown",{key:k,bubbles:true})); const at=()=>document.activeElement.textContent; key("ArrowRight"); key("ArrowRight"); key("ArrowRight"); key("ArrowRight"); key("ArrowLeft"); await wait(1500); const a=at(); key("ArrowRight"); await wait(200); return a+" → "+at()+", "+ok()'; d top api -eo pid,args | grep -vc 'nginx\|PID'
echo "== a page command waits while a question is open"
js 'row("api").focus(); row("api").dispatchEvent(new KeyboardEvent("keydown",{key:"Backspace",bubbles:true})); await until(()=>document.querySelector("dialog")); return "asked"'; $S/app.sh menu page:volumes; js 'await wait(300); const p=document.querySelector("[aria-current]").textContent; document.querySelector("dialog").close(); return "still on "+p'
echo "== Start Engine while it runs"
$S/app.sh menu engine:start; js 'const seen=new Set(); const h=setInterval(()=>seen.add(document.body.dataset.engine),5); await wait(1500); clearInterval(h); return [...seen].join(",")+", "+ok()'
echo "== the menu opens a form at once"
$S/app.sh menu new:volumes; js 'const t=performance.now(); await until(()=>document.querySelector("dialog")); const r=document.querySelector("[aria-current]").textContent+", "+document.querySelector("dialog h2").textContent; document.querySelector("dialog").close(); return r'
echo "== stopping the engine while a request is under way keeps it stopped"
js 'await nav("containers"); await until(()=>row("worker")); row("worker").querySelector("[data-action=square]").click(); await wait(700); document.querySelector("[aria-label=\"Stop Engine\"]").click(); await until(()=>document.querySelector("dialog")); submit(); await until(()=>document.body.dataset.engine==="asleep",25000); const seen=new Set(); const h=setInterval(()=>seen.add(document.body.dataset.engine),20); await wait(5000); clearInterval(h); return "afterwards: "+[...seen].join(",")+"; toast: "+document.getElementById("toasts").innerText.replace(/\n+/g," ")'; pgrep -f "appbin/coble daemon" >/dev/null && echo "ENGINE CAME BACK" || echo "engine stays off"
$S/app.sh stop
