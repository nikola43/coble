#!/bin/bash
# The Mac's localhost from containers, containers by name from everywhere, and `coble shell`.
#   COBLE_HOME=... DOCKER_HOST=unix://... test/names.sh
cd "$(dirname "$0")/.." || exit 1
image=${IMAGE:-alpine:3.25} failed=0 port=$((20000 + RANDOM % 9000))
ok() { if [ "$2" = "$3" ]; then echo "ok    $1"; else echo "WRONG $1: ${2:-nothing} instead of $3"; failed=1; fi; }
ms() { python3 -c 'import time; print(int(time.time() * 1000))'; }
www=$(mktemp -d); echo from-the-mac > "$www/x"
python3 -m http.server --bind 127.0.0.1 -d "$www" $port >/dev/null 2>&1 & server=$!
trap 'kill $server; wait $server 2>/dev/null; docker rm -f n-web n-app n-host >/dev/null 2>&1; docker network rm n-net >/dev/null 2>&1; rm "$www/x"; rmdir "$www"' EXIT
docker network create n-net >/dev/null
for _ in $(seq 50); do curl -s -o /dev/null http://127.0.0.1:$port/x && break; sleep 0.1; done
get="wget -T 5 -qO- http://host.docker.internal:$port/x"
ok "host.docker.internal" "$(docker run --rm $image $get)" from-the-mac
ok "in a network of its own" "$(docker run --rm --network n-net $image $get)" from-the-mac
ok "in the host's network" "$(docker run --rm --network host $image $get)" from-the-mac
ok "with host-gateway" "$(docker run --rm --add-host host.docker.internal:host-gateway $image $get)" from-the-mac
s=$(ms); ok "nobody listens there" "$(docker run --rm $image wget -T 5 -qO- http://host.docker.internal:1/x 2>&1 | grep -c reset)" 1
[ $(($(ms) - s)) -lt 3000 ] || ok "and that is quick" "$(($(ms) - s)) ms" "less"
ok "other names" "$(docker run --rm $image nslookup -type=a example.com | grep 'Name:' | sort -u | tr -d '[:space:]')" Name:example.com

serve() { # <name> <port> <docker options>: replies with its name
  local name=$1 port=$2; shift 2
  docker run -d --init --name "n-$name" "$@" $image nc -lk -p "$port" -e sh -c "read -r _; printf 'HTTP/1.0 200 OK\r\n\r\n$name\n'" >/dev/null
}
serve web 80 --network n-net --label com.docker.compose.service=web --label com.docker.compose.project=shop &
serve app 3000 --expose 3000 &
serve host 8099 --network host &
wait $!
for _ in $(seq 30); do curl -s -m 1 -o /dev/null http://n-host.coble.local:8099 && break; sleep 0.1; done
s=$(ms); ok "a container by name" "$(curl -s -m 9 http://n-web.coble.local)" web
[ $(($(ms) - s)) -lt 1000 ] || ok "and that is quick" "$(($(ms) - s)) ms" "less" # 5 s if macOS misses an IPv6 address
ok "as a Compose service" "$(curl -s -m 9 http://web.shop.coble.local)" web
ok "on the port it declares" "$(curl -s -m 9 http://n-app.coble.local)$(curl -s -m 9 http://n-app.coble.local:3000)" appapp
ok "from another network" "$(docker run --rm $image wget -T 5 -qO- http://n-web.coble.local)" web
docker rm -f n-web >/dev/null; sleep 0.3
ok "gone with the container" "$(curl -s -m 9 http://n-web.coble.local; echo $?)" 6

c() { target/release/coble shell "$@"; }
ok "exit status" "$(c sh -c 'exit 7' </dev/null; echo $?)" 7
ok "no such program" "$(c nonsense </dev/null >/dev/null 2>&1; echo $?)" 127
ok "killed" "$(c sh -c 'kill -9 $$' </dev/null; echo $?)" 137
ok "several lines" "$(c sh -c 'echo a
echo b' </dev/null | tr '\n' ' ')" "a b "
ok "input" "$(printf 'one\ntwo' | c cat)" "$(printf 'one\ntwo')"
ok "any bytes" "$(head -c 300000 target/release/coble | c cat | cmp - <(head -c 300000 target/release/coble) && echo same)" same
ok "a terminal" "$(script -q /dev/null target/release/coble shell tty </dev/null | tr -d '\r\004\b^D')" /dev/pts/0
exit $failed
