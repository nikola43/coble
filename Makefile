GUEST := aarch64-unknown-linux-musl

# Programs remember the paths they were built from, for error messages. Your user name stays out of them.
export CARGO_TARGET_AARCH64_APPLE_DARWIN_RUSTFLAGS := --remap-path-prefix=$(HOME)=~
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUSTFLAGS := --remap-path-prefix=$(HOME)=~

.PHONY: build guest agent test test-engine patches
build: agent                 ## The signed host binary: target/release/coble
	cargo build --release -p coble
	codesign -s - -f --entitlements coble.entitlements target/release/coble

agent:                       ## The guest's PID 1, embedded into the host binary
	cargo build --release -p coble-agent --target $(GUEST)
	@mkdir -p out && cp target/$(GUEST)/release/coble-agent out/

guest:                       ## Kernel and root image (needs any running Docker once)
	docker build --output type=local,dest=out guest

.PHONY: app
app: build                   ## The desktop app: app/src-tauri/target/Coble.app
	app/bundle.sh

test: agent
	cargo test -p coble
	cargo clippy -p coble --all-targets -- -D warnings
	cargo clippy -p coble-agent --target $(GUEST) --all-targets -- -D warnings

# Needs DOCKER_HOST=unix://<COBLE_HOME>/docker.sock, or Coble as Docker's current context.
test-engine: export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUNNER = docker run --rm -v $(CURDIR):$(CURDIR):ro alpine:3.25
test-engine:                 ## Everything that needs the running engine
	cargo test -p coble-agent --target $(GUEST)
	test/runtime.sh
	test/names.sh
	test/mounts.sh
	python3 test/ports.py
	python3 test/listing.py
	@echo "changes from both sides, five programs at a time"  # together they found what each alone did not
	@for t in "bothsides 20" "bothsides 20" "bothsides 20" events replaced; do \
	  set -- $$t; python3 test/$$1.py $$2 & pids="$$pids $$!"; done; \
	  for p in $$pids; do wait $$p || bad=1; done; exit $$bad
	python3 test/kubelet.py
	python3 test/memory.py 20
	test/disks.sh
	test/modules.sh
	test/amd64.sh

# vendor/ holds libkrun's crates with our changes. This writes those changes out for review, and for
# moving to a newer release.
VENDORED := krun-devices-0.1.0-2.0.0 libkrun-2.0.0
patches:
	@mkdir -p patches
	@for c in $(VENDORED); do \
	  name=$${c%-[0-9]*.*.*-*}; name=$${name%-[0-9]*.[0-9]*.[0-9]*}; \
	  orig=$$(ls -d $(HOME)/.cargo/registry/src/*/$$c | head -1); \
	  diff -urN -x '.cargo*' -x Cargo.lock -x target $$orig vendor/$$name \
	    | sed -E "s#^(---|\+\+\+) (.*/)?($$c|vendor/$$name)/([^[:space:]]+).*#\1 $$name/\4#; /^diff /d" > patches/$$name.patch; \
	  echo "patches/$$name.patch: $$(grep -c '^+++' patches/$$name.patch) files, $$(grep -c '^+[^+]' patches/$$name.patch) lines added, $$(grep -c '^-[^-]' patches/$$name.patch) removed"; \
	done
