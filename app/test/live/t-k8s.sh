#!/bin/bash
# The Kubernetes switch, pods and services. usage: t-k8s.sh   (deletes the test engine's old cluster first)
S=$(cd "$(dirname "$0")" && pwd); d() { $S/d.sh "$@"; }; js() { $S/app.sh js "$1"; echo; }; k() { d exec coble-kubernetes kubectl "$@"; }
d start harbour api >/dev/null; printf 'FROM alpine:3.25\nRUN echo built-here > /built\n' | d build -q -t coble-test:1 - >/dev/null
$S/app.sh stop; $S/app.sh start; js "$(cat $S/steps.js); await nav('pods'); await until(()=>document.querySelector('input[switch]')&&!document.querySelector('input[switch]').disabled,15000); await wait(400); document.querySelector('main [aria-label^=Sort]').click(); await wait(150); const b=[...document.querySelectorAll('.menu button')].find(b=>b.textContent.startsWith('Delete the Cluster')); if(b.disabled){ document.querySelector('.menu').hidePopover(); return 'no old cluster'; } b.click(); await until(()=>document.querySelector('dialog')); submit(); await until(()=>!document.querySelector('dialog')||problem(),60000); return 'old cluster deleted '+(problem()??'')"
js "await nav('pods'); await until(()=>/is off/.test(document.querySelector('.note').textContent)); return document.querySelector('main').innerText.replace(/\n+/g,' | ')"
echo "== switch on"
js 'const t=performance.now(), seen=[]; const h=setInterval(()=>{const p=document.querySelector("dialog .progress span")?.textContent.replace(/[\d.,]+ [kMG]?B/g,"…"); if(p&&seen.at(-1)!==p)seen.push(p)},50); document.querySelector("[role=switch], input[switch]").click(); await until(()=>document.querySelector("dialog"),3000); await until(()=>!document.querySelector("dialog")||problem(),240000); clearInterval(h); const p=problem(); return seen.join(" → ")+"; "+(p||"ready")+" after "+((performance.now()-t)/1000).toFixed(1)+" s, "+ok()'
js 'await until(()=>document.querySelector(".row"),60000); await wait(500); return document.querySelector(".list").innerText.replace(/\n+/g," | ")+"\nswitch on: "+document.querySelector("input[switch]").checked'
echo "== a deployment made elsewhere appears by itself"
k create deployment hello --image=nginx:alpine; js 'const t=performance.now(); await until(()=>[...document.querySelectorAll(".row")].some(r=>/hello/.test(r.textContent)&&/1 of 1 ready/.test(r.textContent)),60000); return "ready in the list after "+((performance.now()-t)/1000).toFixed(1)+" s, "+ok()'
js '[...document.querySelectorAll(".row")].find(r=>/hello/.test(r.textContent)).click(); await wait(700); await until(()=>/of one core/.test(document.querySelector(".tiles")?.innerText)); const info=document.querySelector(".body").innerText.replace(/\n+/g," | ").slice(0,520); await tab("Logs"); await wait(400); const l=document.querySelectorAll(".lines > *").length; await tab("Terminal"); await wait(1200); await type("hostname\n"); await wait(400); const s=screenText(); return info+"\nlog lines "+l+"\n"+s+"\n"+ok()'; $S/app.sh shot pods
echo "== an image that was built here"
k run mine --image=coble-test:1 --image-pull-policy=Never --command -- sleep 1000; sleep 3; k get pod mine --no-headers
echo "== service"
k expose deployment hello --type=NodePort --port=80; js 'await nav("services"); await until(()=>row("hello"),15000); row("hello").click(); await wait(600); return document.querySelector(".body").innerText.replace(/\n+/g," | ")+"\n"+ok()'; $S/app.sh shot services
PORT=$(k get svc hello -o jsonpath='{.spec.ports[0].nodePort}'); echo "node port $PORT from the Mac: $(curl -s -m 5 -o /dev/null -w '%{http_code}' http://192.168.218.2:$PORT)"
k -n kube-system wait --for=condition=Ready pod -l k8s-app=kube-dns --timeout=600s # its image may still be on the way
echo "cluster address from a pod: $(k exec mine -- wget -qO- -T 5 http://hello 2>&1 | head -c 60 | tr '\n' ' ')"
echo "== a port of a pod: $(d exec coble-kubernetes sh -c 'kubectl port-forward deployment/hello 18080:80 >/tmp/forward 2>&1 & sleep 2; wget -qO- http://127.0.0.1:18080 | head -c 60 | tr "\n" " "; kill %1; grep -i error /tmp/forward')"
echo "== kubeconfig"; stat -f '%Sp %N' $S/apphome/kubeconfig; grep -E "server|current-context" $S/apphome/kubeconfig; command -v kubectl >/dev/null && KUBECONFIG=$S/apphome/kubeconfig kubectl get nodes
echo "== delete a pod"; js 'await nav("pods"); await until(()=>row("mine")); row("mine").querySelector("[data-action=trash-2]").click(); await wait(100); submit(); await gone(); await until(()=>!row("mine"),60000); return "gone, "+ok()'
echo "== switch off"; js 'const t=performance.now(); document.querySelector("input[switch]").click(); await until(()=>document.querySelector("dialog")); const q=document.querySelector("dialog").innerText.replace(/\n+/g," | "); submit(); await gone(); await wait(400); return q+"\noff after "+((performance.now()-t)/1000).toFixed(1)+" s: "+document.querySelector(".note").innerText.replace(/\n+/g," | ")+", "+ok()'
echo "still running: $(d ps --format '{{.Names}}' | grep -c 'k8s_\|kubernetes')"
$S/app.sh stop
