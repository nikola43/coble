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
