#!/bin/bash
# What Docker can ask of the program that starts containers: limits, rights, name spaces, exit codes, builds.
# Needs DOCKER_HOST=unix://<COBLE_HOME>/docker.sock, or Coble as Docker's current context.
A=alpine:3.25 bad=0
is() { if [ "$2" = "$3" ]; then echo "ok    $1"; else echo "WRONG $1: wanted '$3', got '$2'"; bad=1; fi; }
r() { docker run --rm "$@" 2>&1 | tr -d '\r' | tr '\n' ' ' | sed 's/ $//'; }
code() { "$@" >/dev/null 2>&1; echo $?; }
trap 'docker rm -f rt rt-health rt-again rt-other >/dev/null 2>&1; docker rmi -f rt:1 >/dev/null 2>&1; docker volume rm -f rt-v >/dev/null 2>&1' EXIT
docker rm -f rt rt-health rt-again rt-other >/dev/null 2>&1; docker pull -q $A >/dev/null 2>&1

is "exit code" "$(code docker run --rm $A sh -c 'exit 42')" 42
is "exit code: no such program" "$(code docker run --rm $A nothing-here)" 127
is "exit code: not a program" "$(code docker run --rm $A /etc)" 126
is "exit code: killed" "$(code docker run --init --rm $A sh -c 'kill -9 $$')" 137
is "message for a missing program" "$(docker run --rm $A nothing-here 2>&1 | grep -c -i 'executable file.*not found')" 1
is "a folder over a file is refused" "$(code docker run --rm -v /etc:/etc/passwd $A true)" 125
is "user, group, folder, variable" "$(r -u 1000:1001 --group-add 7 -w /srv -e X=y $A sh -c 'echo $(id -u) $(id -g) $(id -G) $PWD $X')" "1000 1001 1001 7 /srv y"
is "host name" "$(r --hostname box $A hostname)" box
is "init" "$(r --init $A sh -c 'cat /proc/1/comm')" docker-init
is "read-only, with a tmpfs" "$(r --read-only --tmpfs /t:size=1m,mode=1770 $A sh -c 'touch /x 2>&1 | grep -c Read-only; touch /t/x && stat -c %a /t')" "1 1770"
is "no rights" "$(r --cap-drop ALL $A grep CapEff /proc/self/status)" "CapEff:	0000000000000000"
is "one right" "$(r --cap-drop ALL --cap-add NET_BIND_SERVICE $A grep CapEff /proc/self/status)" "CapEff:	0000000000000400"
is "usual rights" "$(r $A grep CapEff /proc/self/status)" "CapEff:	00000000a80425fb"
is "all rights" "$(r --privileged $A grep CapEff /proc/self/status)" "CapEff:	000001ffffffffff"
is "system calls are filtered" "$(r $A grep '^Seccomp:' /proc/self/status) $(r --security-opt seccomp=unconfined $A grep '^Seccomp:' /proc/self/status)" "Seccomp:	2 Seccomp:	0"
is "a filtered call fails" "$(r $A sh -c 'unshare -U true 2>&1 | grep -c "not permitted"')" 1
is "no new rights" "$(r --security-opt no-new-privileges $A grep NoNewPrivs /proc/self/status)" "NoNewPrivs:	1"
is "hidden and read-only parts of /proc" "$(r $A sh -c 'wc -c < /proc/kcore; echo 1 2>/dev/null > /proc/sys/kernel/domainname || echo refused')" "0 refused"
is "files, processes, memory, shares" "$(r --ulimit nofile=77:88 --pids-limit 55 -m 64m --memory-swap 64m --cpus 0.5 --cpu-shares 512 $A sh -c 'ulimit -n; cd /sys/fs/cgroup; cat pids.max memory.max cpu.max')" "77 55 67108864 50000 100000"
is "chosen processors" "$(r --cpuset-cpus 0,2 $A nproc)" 2
is "too much memory" "$(docker run --name rt -m 16m --memory-swap 16m $A sh -c 'exec tail /dev/zero' >/dev/null 2>&1; docker inspect -f '{{.State.OOMKilled}} {{.State.ExitCode}}' rt; docker rm rt >/dev/null)" "true 137"
is "kernel setting" "$(r --sysctl net.ipv4.ip_unprivileged_port_start=99 $A cat /proc/sys/net/ipv4/ip_unprivileged_port_start)" 99
is "shared memory" "$(r --shm-size 8m $A sh -c 'df -k /dev/shm | awk "END {print \$2}"')" 8192
is "a device" "$(r --device /dev/fuse:/dev/f:r $A sh -c 'test -c /dev/f && head -c0 /dev/f && (: > /dev/f) 2>/dev/null || echo only-read')" only-read
is "no other device" "$(r --cap-add MKNOD $A sh -c 'mknod /d b 253 0 && head -c1 /d 2>&1 | grep -c "not permitted"')" 1
is "the host's name spaces" "$(r --pid host --network host --ipc host --uts host --cgroupns host --privileged $A sh -c 'for n in pid net ipc uts cgroup; do [ $(readlink /proc/1/ns/$n) = $(readlink /proc/self/ns/$n) ] && echo $n; done')" "pid net ipc uts cgroup"
is "none of the host's" "$(r --network none $A sh -c 'ls /sys/class/net; ls /proc | grep -c "^[0-9]"')" "lo 3"
is "volume and folders" "$(r -v rt-v:/v -v /tmp:/m:ro --mount type=tmpfs,dst=/t $A sh -c 'touch /v/x /t/x && ls /v; touch /m/x 2>&1 | grep -c Read-only; grep -c " /t tmpfs" /proc/mounts')" "x 1 1"
is "adjusted score for lack of memory" "$(r --oom-score-adj 321 $A cat /proc/self/oom_score_adj)" 321

docker run -d --name rt --stop-signal INT $A sh -c 'trap "echo bye; exit 5" INT; while :; do sleep .1; done' >/dev/null
is "exec: user, folder, variable" "$(docker exec -u 5 -w /tmp -e A=b rt sh -c 'echo $(id -u) $PWD $A')" "5 /tmp b"
is "exec: exit codes" "$(code docker exec rt sh -c 'exit 9') $(code docker exec rt nothing-here) $(code docker exec rt /etc)" "9 127 126"
is "exec: input" "$(echo hello | docker exec -i rt cat)" hello
is "exec: terminal" "$(docker exec -t rt sh -c 'test -t 0 && test -t 1 && echo yes' | tr -d '\r')" yes
is "exec: more rights" "$(docker exec --privileged rt grep CapEff /proc/self/status)" "CapEff:	000001ffffffffff"
is "exec: in the background" "$(docker exec -d rt touch /done; for i in $(seq 40); do docker exec rt test -e /done && echo there && break; done)" there
is "top" "$(docker top rt -o pid,comm | grep -c sh)" 1
is "pause" "$(docker pause rt >/dev/null; docker inspect -f '{{.State.Status}}' rt; docker unpause rt >/dev/null; docker inspect -f '{{.State.Status}}' rt)" "paused
running"
is "new limits while it runs" "$(docker update -m 99m --memory-swap 99m --pids-limit 44 --cpus 2 rt >/dev/null; docker exec rt sh -c 'cd /sys/fs/cgroup; cat memory.max pids.max cpu.max' | tr '\n' ' ')" "103809024 44 200000 100000 "
is "stats" "$(docker stats --no-stream --format '{{.PIDs}} {{.MemUsage}}' rt | grep -c 'MiB / 99MiB\|KiB / 99MiB')" 1
is "a signal, and the exit code" "$(docker stop rt >/dev/null; docker logs rt; docker inspect -f '{{.State.ExitCode}}' rt)" "bye
5"
is "start again, copy, differences" "$(docker start rt >/dev/null; docker exec rt sh -c 'echo z > /z'; docker cp rt:/z - | tar xO; docker diff rt | grep -c '^A /z')" "z
1"
docker rm -f rt >/dev/null
docker run -d --name rt-health --health-cmd 'test -e /well' --health-interval 200ms --health-retries 2 --health-start-period 0s $A sh -c 'sleep 2; touch /well; sleep 100' >/dev/null
for i in $(seq 90); do s=$(docker inspect -f '{{.State.Health.Status}}' rt-health); case "$seen" in *" $s") ;; *) seen="$seen $s";; esac; [ "$s" = healthy ] && break; sleep .1; done
is "health check" "$(echo $seen | sed 's/^starting //')" "unhealthy healthy"
docker run -d --name rt-again --restart on-failure:2 $A sh -c 'exit 3' >/dev/null; for i in $(seq 60); do [ "$(docker inspect -f '{{.State.Status}}' rt-again)" = exited ] && break; sleep .1; done
is "restarts after a failure" "$(docker inspect -f '{{.RestartCount}} {{.State.ExitCode}}' rt-again)" "2 3"
docker run -d --name rt-other --network none --ipc shareable $A sleep 100 >/dev/null
is "another container's name spaces" "$(r --network container:rt-other --pid container:rt-other --ipc container:rt-other $A sh -c 'cat /proc/1/comm; ls /sys/class/net')" "sleep lo"

secret=$(mktemp); echo secret > "$secret"
printf '%s\n' 'FROM alpine:3.25' 'RUN --mount=type=cache,target=/c echo 1 > /c/x && test -e /c/x' 'RUN --mount=type=secret,id=s cat /run/secrets/s > /s' \
  'RUN --mount=type=tmpfs,target=/t --network=none ls /sys/class/net > /net' 'USER 1000' 'WORKDIR /home' 'RUN id -u > /tmp/id' 'RUN cat /s /net /tmp/id > /tmp/all' 'CMD cat /tmp/all' |
  docker build -q --no-cache --secret id=s,src="$secret" -t rt:1 - >/dev/null; rm "$secret"
is "a build" "$(r rt:1)" "secret lo 1000"
is "a build that fails" "$(printf 'FROM alpine:3.25\nRUN exit 7\n' | docker build - 2>&1 | grep -c 'exit code: 7\|returned a non-zero code: 7')" "$(printf 'FROM alpine:3.25\nRUN exit 7\n' | docker build - 2>&1 | grep -c 'exit code: 7')"
is "a build for amd64" "$(printf 'FROM alpine:3.25\nRUN uname -m\n' | docker build --platform linux/amd64 --no-cache --progress plain - 2>&1 | grep -c ' x86_64$')" 1
[ $bad = 0 ] && echo "$(docker info -f '{{.DefaultRuntime}}') does all of it"
exit $bad
