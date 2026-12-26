#!/bin/bash
# demo.sh [distribution of the first machine] [of the second] : fills the test engine with made-up projects, for the pictures in the README. Run it in the folder that setup.sh made.
# About 400 MB of downloads. Needs "memory_mib": 4096 in apphome/config.json for everything at once.
set -euo pipefail
S=$(cd "$(dirname "$0")" && pwd); D=$S/demo; d() { "$S/d.sh" "$@"; }; mkdir -p "$D"/{harbour-shop/api,harbour-shop/site,tide-watch/sensor,docs}
cat > "$D/harbour-shop/compose.yaml" <<'Y'
services:
  web:
    image: nginx:alpine
    ports: ["8080:80"]
    volumes: ["./site:/usr/share/nginx/html:ro"]
  api:
    build: ./api
    ports: ["3000:3000"]
    environment: { DATABASE_URL: "postgres://shop@db/shop", CACHE_URL: "redis://cache:6379", LOG_LEVEL: info }
    volumes: ["uploads:/uploads"]
    depends_on: { db: { condition: service_healthy } }
  worker:
    build: ./api
    command: node worker.js
    depends_on: [api]
  db:
    image: postgres:17-alpine
    environment: { POSTGRES_USER: shop, POSTGRES_HOST_AUTH_METHOD: trust }
    volumes: ["database:/var/lib/postgresql/data"]
    healthcheck: { test: [CMD, pg_isready, -U, shop], interval: 1s, retries: 60 }
  cache:
    image: valkey/valkey:8-alpine
volumes: { database: , uploads: }
Y
cat > "$D/harbour-shop/api/Dockerfile" <<'Y'
FROM node:22-alpine
WORKDIR /app
COPY *.js ./
RUN node --check server.js && node --check worker.js
USER node
EXPOSE 3000
CMD ["node", "server.js"]
Y
cat > "$D/harbour-shop/api/server.js" <<'Y'
const { createServer } = require("node:http"), { pbkdf2 } = require("node:crypto");
createServer((req, res) => {
  const start = performance.now(), code = req.url.includes("9") ? 404 : req.method === "POST" ? 201 : 200;
  pbkdf2(req.url, "salt", Math.floor(2e3 + Math.random() * 3e4), 32, "sha256", (_, key) => {
    res.writeHead(code, { "content-type": "application/json" }).end(JSON.stringify({ ok: code < 400, id: key.toString("hex") }));
    console.log(`${req.method.padEnd(4)} ${req.url.padEnd(26)} ${code}  ${(performance.now() - start).toFixed(1)} ms`);
  });
}).listen(3000, () => console.log("harbour-shop api is listening on port 3000"));
Y
cat > "$D/harbour-shop/api/worker.js" <<'Y'
const pages = ["GET /products", "GET /products/anchor", "GET /products/rope-12mm", "GET /products/lantern", "POST /cart", "GET /cart", "GET /orders/2041", "POST /orders", "GET /orders/2049", "GET /health"];
let sent = 0;
setInterval(() => console.log(`queue is empty, ${sent} jobs done`), 5000);
(async () => { for (;;) { const [method, path] = pages[Math.floor(Math.random() * pages.length)].split(" "); await fetch("http://api:3000" + path, { method }).catch(() => {}); sent++; await new Promise((r) => setTimeout(r, 40 + Math.random() * 400 * (1 + Math.sin(Date.now() / 9000)))); } })();
Y
echo '<!doctype html><title>Harbour Shop</title><h1>Harbour Shop</h1><p>Anchors, ropes and lanterns.</p>' > "$D/harbour-shop/site/index.html"
cat > "$D/tide-watch/compose.yaml" <<'Y'
services:
  dashboard: { image: "nginx:alpine", ports: ["3030:80"] }
  metrics: { build: ./sensor, command: python -m http.server 9090 -d /metrics, ports: ["9090:9090"], volumes: ["metrics:/metrics"] }
  sensor: { build: ./sensor }
volumes: { metrics: }
Y
printf 'FROM python:3.13-alpine\nCOPY sensor.py /\nCMD ["python", "-u", "/sensor.py"]\n' > "$D/tide-watch/sensor/Dockerfile"
cat > "$D/tide-watch/sensor/sensor.py" <<'Y'
import math, time
while True:
    t = time.time()
    print(f"tide {2.4 + 1.6 * math.sin(t / 7000):.2f} m   wind {12 + 5 * math.sin(t / 40):.1f} kn   water {8.4 + math.sin(t / 900) / 3:.1f} °C")
    time.sleep(1)
Y
printf 'FROM alpine:3.25 AS build\nRUN mkdir /site && echo "<h1>Pilot book</h1>" > /site/index.html\nFROM nginx:alpine\nCOPY --from=build /site /usr/share/nginx/html\n' > "$D/docs/Dockerfile"
printf 'FROM alpine:3.25\nRUN echo "checking the links" && test -f /site/links.txt\n' > "$D/docs/Dockerfile.check"
d rm -f harbour api finished harbour-shop-web-1 harbour-shop-worker-1 >/dev/null 2>&1 || true; d network rm harbour-shop_default >/dev/null 2>&1 || true
d compose --project-directory "$D/harbour-shop" up -d --build --quiet-pull 2>&1 | tail -1
d compose --project-directory "$D/tide-watch" up -d --build --quiet-pull 2>&1 | tail -1
d build -q -t pilot-book "$D/docs" >/dev/null; d build -q -f "$D/docs/Dockerfile.check" "$D/docs" >/dev/null 2>&1 || true
d run -d --name pilot-book -p 8090:80 pilot-book >/dev/null; d run -d --name mailbox -p 8025:8025 -v mailbox:/data python:3.13-alpine python -m http.server 8025 -d /data >/dev/null
d run --name import-orders -v harbour-shop_uploads:/uploads alpine:3.25 sh -c 'cd /uploads; mkdir -p products invoices/2026; for i in anchor rope-12mm lantern compass fender; do head -c $((RANDOM * 9 + 40000)) /dev/urandom > products/$i.jpg; done; for i in 2039 2040 2041 2042; do head -c $((RANDOM + 9000)) /dev/urandom > invoices/2026/$i.pdf; done; printf "id,name,price\n1,Anchor,189.00\n2,Rope 12 mm,2.40\n3,Lantern,59.00\n" > products.csv; echo "12 files imported"' >/dev/null
d volume create pnpm-store >/dev/null
"$S/app.sh" stop; "$S/app.sh" start; js() { "$S/app.sh" js "$1"; echo; }; js "$(cat "$S/steps.js"); return 'pages ready'"
for m in workbench:${1:-ubuntu-26.04} lighthouse:${2:-alpine-3.24}; do
  d inspect ${m%:*} >/dev/null 2>&1 || js "await nav('machines'); document.querySelector('[aria-label=\"New Machine\"]').click(); await wait(200); fill({ name: '${m%:*}', distro: '${m#*:}' }); submit(); await until(()=>!document.querySelector('dialog')||problem(), 400000); return '${m%:*}: '+(problem()??'made')"
done
js "await nav('pods'); await until(()=>document.querySelector('input[switch]')&&!document.querySelector('input[switch]').disabled,15000); await wait(400); if(!document.querySelector('input[switch]').checked){ document.querySelector('input[switch]').click(); await until(()=>document.querySelector('dialog')); await until(()=>!document.querySelector('dialog')||problem(),400000);} return 'Kubernetes: '+(problem()??'on')"
d exec -i coble-kubernetes kubectl apply -f - >/dev/null <<'Y'
apiVersion: apps/v1
kind: Deployment
metadata: { name: storefront }
spec: { replicas: 3, selector: { matchLabels: { app: storefront } }, template: { metadata: { labels: { app: storefront } }, spec: { containers: [{ name: web, image: "nginx:alpine" }] } } }
---
apiVersion: apps/v1
kind: Deployment
metadata: { name: checkout }
spec: { replicas: 2, selector: { matchLabels: { app: checkout } }, template: { metadata: { labels: { app: checkout } }, spec: { containers: [{ name: api, image: "nginx:alpine" }] } } }
---
apiVersion: v1
kind: Service
metadata: { name: storefront }
spec: { type: LoadBalancer, selector: { app: storefront }, ports: [{ port: 8088, targetPort: 80 }] }
---
apiVersion: v1
kind: Service
metadata: { name: checkout }
spec: { selector: { app: checkout }, ports: [{ port: 80 }] }
Y
"$S/app.sh" stop; d ps -a --format '{{.Names}}: {{.Status}}'
