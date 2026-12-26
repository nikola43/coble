#!/bin/bash
# Programs for amd64: compilers, Go's preemption, signals, memory order.
# Needs DOCKER_HOST. Leaves its image.
cd "$(dirname "$0")/.." || exit 1
failed=0 tag=coble-test-amd64
ok() { if [ "$2" = "$3" ]; then echo "ok    $1"; else echo "WRONG $1: ${2:-nothing} instead of ${3:-nothing}"; failed=1; fi; }
run() { docker run --rm -i --platform linux/amd64 -v "$PWD/test:/test:ro" "$@" 2>&1; }

docker build -q --platform linux/amd64 -t $tag - >/dev/null <<'IMAGE' || exit 1
FROM alpine:3.25
RUN apk add --no-cache gcc musl-dev go && ls -A /root > /left-behind
IMAGE
ok "architecture" "$(run $tag uname -m)" x86_64
ok "nothing left behind in a new image" "$(run $tag cat /left-behind)" ""
# The translator runs a setuid program with root's rights, so it must not take orders from whoever starts it:
# where to write a log, which file to run instead.
ok "setuid programs take no orders" "$(run $tag sh -c '
printf "#include <stdio.h>\n#include <unistd.h>\nint main() { printf(\"%%d \", geteuid()); }" | gcc -x c -o /bin/rooted - && chmod 4755 /bin/rooted
su -s /bin/sh nobody -c "FEX_SILENTLOG=0 FEX_OUTPUTLOG=/etc/log rooted; FEX_EXECVEFD=7 rooted 7</bin/echo; QEMU_LOG=page QEMU_LOG_FILENAME=/etc/log rooted"
ls /etc/log 2>/dev/null')" "0 0 0 "
ok "go run, goroutines and garbage collection" "$(run $tag sh -c 'cd /tmp && cat > m.go && go run m.go' <<'GO'
package main

import ("fmt"; "runtime"; "sync")

func fib(n int) int { if n < 2 { return n }; return fib(n-1) + fib(n-2) }

func main() {
	var wait sync.WaitGroup
	results := make([]int, 64)
	for i := range results {
		wait.Add(1)
		go func() { defer wait.Done(); results[i] = fib(27); runtime.GC() }()
	}
	wait.Wait()
	sum := 0
	for _, r := range results { sum += r }
	fmt.Println(sum)
}
GO
)" 12570752
run $tag sh -c 'gcc -O2 -Wno-unused-result -o /tmp/t /test/amd64.c && /tmp/t'
ok "signals and memory order" $? 0
exit $failed
