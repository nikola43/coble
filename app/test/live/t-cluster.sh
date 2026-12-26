#!/bin/bash
# Moves a cluster of an older version to today's recipe, deletes it from the Pods page and turns on a new one. Prints PASS or FAIL for each claim.
S=$(cd "$(dirname "$0")" && pwd); d() { $S/d.sh "$@"; }; js() { $S/app.sh js "$1"; echo; }
is() { [ "$2" = "$3" ] && echo "PASS $1" || echo "FAIL $1: wanted '$3', got '$2'"; }
inside() { d run --rm --privileged --pid host alpine:3.25 nsenter -t 1 -m -- sh -c "$1"; }
cat > $S/pvc.yaml <<'YAML'
apiVersion: v1
kind: PersistentVolumeClaim
metadata: { name: keep }
spec: { accessModes: [ReadWriteOnce], resources: { requests: { storage: 10Mi } } }
---
apiVersion: v1
kind: Pod
metadata: { name: writer }
spec:
  containers: [{ name: main, image: "alpine:3.25", command: [sh, -c, "echo kept > /data/file; sleep 1000"], volumeMounts: [{ name: d, mountPath: /data }] }]
  volumes: [{ name: d, persistentVolumeClaim: { claimName: keep } }]
YAML
$S/app.sh stop; $S/app.sh start; js "$(cat $S/steps.js); await nav('pods'); await until(()=>document.querySelector('input[switch]')&&!document.querySelector('input[switch]').disabled,15000); await wait(400); if(!document.querySelector('input[switch]').checked){ document.querySelector('input[switch]').click(); await until(()=>document.querySelector('dialog')); await until(()=>!document.querySelector('dialog')||problem(),400000);} return 'cluster on '+(problem()??'')"
for i in $(seq 60); do d exec coble-kubernetes kubectl get --raw /openapi/v2 >/dev/null 2>&1 && break; sleep .5; done # the engine may just have started
d exec -i coble-kubernetes kubectl apply -f - < $S/pvc.yaml; d exec coble-kubernetes kubectl wait --for=condition=Ready pod/writer --timeout=120s
for i in $(seq 40); do kept=$(d exec coble-kubernetes kubectl exec writer -- cat /data/file 2>/dev/null) && break; sleep .5; done # a cluster that was just turned on again answers before it reaches its node
is "the pod wrote to its volume" "$kept" kept; [ $i = 1 ] || echo "      (after $i tries)"
images=$(d images -q | sort -u | wc -l); others=$(d ps -aq --filter label=dev.coble.machine | wc -l)
is "cluster has files before" "$(inside 'ls /var/lib/rancher/k3s | grep -c -E "server|storage"')" 2
echo "before: $(inside 'grep -c /var/lib/kubelet/ /proc/mounts') kubelet mounts, $(d ps -aq --filter label=io.kubernetes.pod.namespace | wc -l | tr -d ' ') pod containers"
# A cluster from an older version of the app: off, its container swapped for one with the old label, on again. It has to be the same cluster.
flip() { js 'const t=performance.now(); document.querySelector("input[switch]").click(); await until(()=>document.querySelector("dialog")); '"$1"' await until(()=>!document.querySelector("dialog")||problem(),120000); return problem()?"FAIL "+problem():"PASS switched '$2' in "+((performance.now()-t)/1000).toFixed(1)+" s"'; }
flip 'submit();' off
d rm coble-kubernetes >/dev/null; d create --name coble-kubernetes --label dev.coble.kubernetes=1 rancher/k3s:v1.37.4-k3s1 server >/dev/null
flip '' on
is "the cluster has today's recipe" "$(d inspect -f '{{index .Config.Labels "dev.coble.kubernetes"}}' coble-kubernetes)" "$(sed -n 's/^const RECIPE = "\([0-9]*\)".*/\1/p' $S/repo/app/ui/js/pages/kubernetes.js)"
for i in $(seq 60); do kept=$(d exec coble-kubernetes kubectl exec writer -- cat /data/file 2>/dev/null) && break; sleep .5; done
is "its pod and its files are still there" "$kept" kept; echo "      (after $i tries)"
is "the node is known again" "$(d exec coble-kubernetes kubectl get nodes --no-headers | awk '{print $1, $2}')" "coble Ready"

js 'await nav("pods"); await until(()=>document.querySelector("input[switch]")?.checked,20000); document.querySelector("main [aria-label^=Sort]").click(); await wait(150); const b=[...document.querySelectorAll(".menu button")].find(b=>b.textContent.startsWith("Delete the Cluster")); if(!b) return "FAIL no menu entry, menus: "+[...document.querySelectorAll("main [aria-haspopup]")].map(b=>b.ariaLabel); b.click(); await until(()=>document.querySelector("dialog")); window.t0=performance.now(); submit(); await until(()=>!document.querySelector("dialog")||problem(),60000); return problem()?"FAIL "+problem():"PASS deleted after "+((performance.now()-t0)/1000).toFixed(1)+" s, "+ok()'
is "no cluster container" "$(d ps -aq --filter label=dev.coble.kubernetes | wc -l | tr -d ' ')" 0
is "no pod container" "$(d ps -aq --filter label=io.kubernetes.pod.namespace | wc -l | tr -d ' ')" 0
is "no unnamed volume" "$(d volume ls -q | grep -cE '^[0-9a-f]{64}$')" 0
is "no kubelet mount" "$(inside 'grep -c /var/lib/kubelet/ /proc/mounts')" 0
is "no file left" "$(inside 'find /var/lib/rancher/k3s /var/lib/kubelet /var/lib/cni /var/log/pods -mindepth 1 | wc -l' | tr -d ' ')" 0
is "images stay" "$(d images -q | sort -u | wc -l)" "$images"
is "machines stay" "$(d ps -aq --filter label=dev.coble.machine | wc -l)" "$others"
js 'await until(()=>!document.querySelector("input[switch]").checked); document.querySelector("main [aria-label^=Sort]").click(); await wait(150); const m=[...document.querySelectorAll(".menu button")].find(b=>b.textContent.startsWith("Delete the Cluster")); const r=(m.disabled?"PASS":"FAIL")+" menu entry is off without a cluster"; document.querySelector(".menu").hidePopover?.(); return r'
js 'const t=performance.now(); document.querySelector("input[switch]").click(); await until(()=>document.querySelector("dialog")); await until(()=>!document.querySelector("dialog")||problem(),120000); return problem()?"FAIL "+problem():"PASS new cluster after "+((performance.now()-t)/1000).toFixed(1)+" s, "+ok()'
d exec -i coble-kubernetes kubectl apply -f - < $S/pvc.yaml > /dev/null 2>$S/err.txt; is "first pod is accepted at once" "$(cat $S/err.txt)" ""
is "new cluster is empty" "$(d exec coble-kubernetes kubectl get pv --no-headers 2>&1)" "No resources found"
$S/app.sh stop
