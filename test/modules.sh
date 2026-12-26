#!/bin/bash
# Features that the kernel loads as modules when something first asks for them.
# Needs DOCKER_HOST. Leaves the images, removes the rest. SWARM=1 also makes and leaves a swarm.
cd "$(dirname "$0")/.." || exit 1
failed=0 tag=coble-test-modules
ok() { if [ "$2" = "$3" ]; then echo "ok    $1"; else echo "WRONG $1: ${2:-nothing} instead of $3"; failed=1; fi; }
clean() { docker rm -f -v $tag-nfs >/dev/null 2>&1; docker volume rm -f $tag-nfs >/dev/null 2>&1; }
trap clean EXIT; clean

docker build -q -t $tag - >/dev/null <<'IMAGE' || exit 1
FROM alpine:3.25
RUN apk add --no-cache nfs-utils iptables iptables-legacy iproute2-tc iproute2-minimal ipvsadm python3
IMAGE
run() { docker run --rm --cap-add NET_ADMIN $tag "$@" 2>&1; }

# A server in one container, and Docker's own NFS volume in another.
docker run -d --name $tag-nfs --privileged -v /export $tag sh -c '
  mount -t nfsd nfsd /proc/fs/nfsd; mkdir -p /var/lib/nfs/v4recovery
  echo "/export *(rw,fsid=0,no_subtree_check,no_root_squash,insecure)" > /etc/exports
  echo 10 > /proc/fs/nfsd/nfsv4leasetime; echo 10 > /proc/fs/nfsd/nfsv4gracetime # no writes for so long, or 90 s
  exportfs -a && rpc.nfsd -N 3 4 && exec rpc.mountd -N 3 -F' >/dev/null
ip=$(docker inspect -f '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}' $tag-nfs)
docker volume create -o type=nfs -o o="addr=$ip,nfsvers=4,rw" -o device=:/ $tag-nfs >/dev/null
ok "iptables-legacy" "$(run sh -c 'iptables-legacy -t nat -A POSTROUTING -j MASQUERADE && iptables-legacy -t nat -S POSTROUTING | tail -1')" "-A POSTROUTING -j MASQUERADE"
ok "ip6tables-legacy" "$(run sh -c 'ip6tables-legacy -A INPUT -p tcp --dport 9 -j REJECT && ip6tables-legacy -S INPUT | grep -c dport')" 1
ok "tc delays packets" "$(run sh -c 'tc qdisc add dev lo root netem delay 30ms && ping -c 2 127.0.0.1 | sed -n "s|.*min/avg/max = \([0-9]*\).*|\1|p" | awk "{print (\$1 >= 60 && \$1 < 100)}"')" 1
ok "tc filters" "$(run sh -c 'tc qdisc add dev eth0 clsact && tc filter add dev eth0 egress matchall action drop && tc filter show dev eth0 egress | grep -c drop')" 1
ok "SCTP" "$(run python3 -c '
import socket as s
a = s.socket(s.AF_INET, s.SOCK_STREAM, 132); a.bind(("127.0.0.1", 0)); a.listen()
b = s.socket(s.AF_INET, s.SOCK_STREAM, 132); b.connect(a.getsockname()); b.send(b"sctp")
print(a.accept()[0].recv(9).decode())')" sctp
ok "IPVS" "$(run sh -c 'ipvsadm -A -t 10.9.9.9:80 -s rr && ipvsadm -a -t 10.9.9.9:80 -r 127.0.0.1:80 -m && ipvsadm -Ln | grep -c 127.0.0.1')" 1
ok "IPsec" "$(run sh -c 'ip xfrm state add src 10.0.0.1 dst 10.0.0.2 proto esp spi 1 mode tunnel aead "rfc4106(gcm(aes))" 0x0102030405060708090a0b0c0d0e0f1011121314 128 && ip xfrm state | grep -c "proto esp"')" 1

for _ in $(seq 50); do docker exec $tag-nfs nc -z 127.0.0.1 2049 && break; sleep 0.1; done
ok "an NFS volume" "$(docker run --rm -v $tag-nfs:/m $tag sh -c 'echo over nfs > /m/a; stat -f -c %T /m; cat /m/a' 2>&1 | tr '\n' ' ')" "nfs over nfs "
ok "arrives at the server" "$(docker exec $tag-nfs cat /export/a)" "over nfs"

if [ -n "$SWARM" ]; then
  docker swarm init --advertise-addr 127.0.0.1 >/dev/null
  docker service create -q --name $tag --replicas 2 --publish 18099:80 nginx:alpine >/dev/null
  ok "a swarm service" "$(curl -s --retry 20 --retry-connrefused --retry-delay 1 -o /dev/null -w '%{http_code}' http://localhost:18099)" 200
  docker service rm $tag >/dev/null; docker swarm leave --force >/dev/null
fi
exit $failed
