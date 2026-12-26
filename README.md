# Coble

Linux containers on a Mac, in one small Rust process that is gone when you don't use it.

Coble is a Docker engine with a desktop app. The `docker` and `docker compose` commands, your
images and your Compose files work as they are. The first `docker` command starts a small Linux
virtual machine in about half a second. A minute after the last container has stopped, it powers
off again and uses no memory and no CPU at all.

- **Needs** a Mac with Apple silicon and macOS 26 or later. Intel Macs are not supported.
- **Free of root.** No admin password, no kernel extension, no helper tool.

## Compared with OrbStack

Coble against OrbStack 2.2.5, taking turns on the same Mac (M1 Pro, 16 GB, macOS 27.0.1, 23 December
2026), both with 10 processors and a ceiling of 8 GB. Medians; the last column says who is faster or
needs less.

| | Coble | OrbStack | |
|---|---:|---:|---|
| `docker run --rm alpine true`, ms | 137 | 307 | **2.2×** |
| `docker exec`, ms | 42 | 59 | **1.4×** |
| `compose up --wait`: web, cache, database, ms | 2,351 | 3,729 | **1.6×** |
| Memory with Kubernetes and one nginx, after 2 minutes, MB | 1,301 | 3,591 | **2.8×** |
| Processor use while they wait, % | 25.9 | 19.9 | OrbStack 1.3× |
| Mac folder: unpack 20,000 files, ms | 2,420 | 3,320 | **1.4×** |
| Mac folder: read them, ms | 1,070 | 1,770 | **1.7×** |
| Mac folder: delete 40,000 files, ms | 2,670 | 3,190 | **1.2×** |
| Volume: unpack 20,000 files, ms | 260 | 430 | **1.7×** |
| PostgreSQL, 1 client, queries/s | 48,251 | 55,495 | OrbStack 1.2× |
| PostgreSQL, 16 clients, queries/s | 215,967 | 176,279 | **1.2×** |
| PostgreSQL, 64 clients, queries/s | 232,424 | 225,193 | same |
| Redis, 1 client, requests/s | 147,541 | 168,539 | OrbStack 1.1× |
| Redis, 50 clients, requests/s | 341,981 | 267,775 | **1.3×** |
| Start Node for amd64, ms | 477 | 855 | **1.8×** |
| Python loop, amd64, ms | 1,194 | 1,537 | **1.3×** |

**Where OrbStack is ahead:** a database with a single client gets about 15 % more answers per second,
and with Kubernetes on, OrbStack uses less of the processor at rest.

**Memory and processor at rest** are compared with Kubernetes on in both, because this OrbStack runs that
way. Without it, Coble needs 545 MB and 1.2 % with one nginx, and nothing at all a minute after the last
container has stopped.

**Start:** from powered off, Coble answers after 0.5 s, and the first container is done after 0.65 s.
This OrbStack had containers running and was not stopped for the test;
[ComputingForGeeks](https://computingforgeeks.com/docker-desktop-vs-orbstack-vs-colima/) measured
1.7 and 3.0 s for it on an M4.

`bench/compare.py` repeats all of this on your Mac. Every value and the method are in
[docs/PLAN.md](docs/PLAN.md#6-results).

## Install

There is no download yet: Coble is built from source. You need Rust, the `docker` command with the
Compose plugin, and, for the first build only, any running Docker engine (the Linux part is built
in a container).

```sh
brew install docker docker-compose
rustup target add aarch64-unknown-linux-musl

make guest     # Linux kernel and root image, about 15 minutes the first time
make build     # the engine: target/release/coble
make app       # the app:    app/src-tauri/target/Coble.app
```

Then either move `Coble.app` to Applications, open it and press **Start Engine**, or run:

```sh
target/release/coble up
docker context use coble
docker run --rm hello-world
```

`coble up` adds a login item, so that the socket exists after a restart of the Mac, and a Docker
context named `coble`. Your other Docker engines and contexts stay as they are.
`coble uninstall` removes both again and keeps your images and volumes, which are in `~/.coble`.

## The app

- **Docker:** containers with their logs, terminal, files and use of the processor, memory and network;
  volumes, images, builds and networks.
- **Kubernetes:** one switch starts a small cluster ([k3s](https://k3s.io)) that uses the same images.
- **Linux machines:** Ubuntu, Debian, Fedora, Rocky, Alma, openSUSE, Kali and Alpine, each with its
  own init, a user named like you and your Mac's folders.

It stays in the menu bar and uses less than 40 MB while its window is closed. Looking around in it never
wakes the engine.

## Commands

| | |
|---|---|
| `coble up` | Set up the Docker socket and context, start the engine |
| `coble down` | Stop all containers and power off. The next `docker` command starts it again |
| `coble status` | State and memory, without waking the engine |
| `coble shell` | A shell inside the virtual machine |
| `coble logs` | The engine's log |
| `coble uninstall` | Remove the socket, login item and Docker context |

## Network

- **Published ports** (`-p 8080:80`) are on the Mac's `localhost`, TCP and UDP, also those of Swarm
  services. They are only reachable from other computers if you set `"lan": true`.
- **Containers by name:** `web.coble.local` reaches the container `web`, and
  `web.shop.coble.local` the service `web` of the Compose project `shop`. All ports work, nothing
  has to be published. Port 80 goes to the port that the image declares.
- **The Mac from a container:** `host.docker.internal` reaches programs that listen on the Mac's
  `localhost`.

macOS asks once whether your browser or terminal may reach devices on the local network. The
names under `coble.local` need that permission, published ports don't.

## Files

`/Users`, `/Volumes`, `/tmp` and `/var/folders` are shared with containers at the same path. A
container sees a change of the Mac as soon as it opens the file, and programs that watch files
(hot reload) get events. File owners are simple: whoever looks at a file from the Mac owns it.

## Settings

`~/.coble/config.json`. Everything is optional; `coble down` makes a change take effect.

| | Default | |
|---|---|---|
| `cpus` | all of the Mac's | |
| `memory_mib` | half of the Mac's, at most 8192 | A ceiling. What containers free goes back to macOS |
| `disk_gib` | 256 | A ceiling for new disks. Deleted data goes back to macOS |
| `idle_secs` | 60 | Power off after this long without a container or client. 0: never |
| `shares` | see above | Folders that containers may mount |
| `lan` | false | Published ports on every network interface |
| `subnet` | `192.168.217` | Change it if your VPN uses the same |
| `amd64` | `fex` | or `qemu`, see below |

`~/.coble/daemon.json` takes Docker's own
[engine settings](https://docs.docker.com/reference/cli/dockerd/#daemon-configuration-file), such as
`registry-mirrors`. Docker checks the file first. If it has a mistake, the engine starts without
it and says so in `coble logs`.

## Images for amd64

They run with a patched [FEX](https://github.com/FEX-Emu/FEX), which translates the program and
lets the processor keep the memory order of x86. That works for the usual languages and databases.
Known not to work: debuggers and `strace` inside such a container, and `systemd` as its first
process. For anything else that fails, try `"amd64": "qemu"`, which is about seven times slower.

## Limits

- No USB devices in containers, no GPU.
- No BTF and kprobes in the kernel: `bpftrace`, Cilium and Tetragon don't work.
- If a program on the Mac replaces a **single mounted file** (most editors do when they save), the
  container gets "Stale file handle" until it restarts. Mount the folder instead.
- `stat` in a container can be up to about 20 ms behind a change of the Mac, and up to a second
  while a Mac program keeps the file open for writing. Opening the file is always exact.
- Folders on network drives work, but changes by other computers show up late and without events.
- Containers share one Linux kernel, like on any Docker host. Don't run code in them that you would
  not run on a server together with your other containers.
  For speed, the kernel is built without pointer authentication. To have it, set
  `CONFIG_ARM64_PTR_AUTH=y` in `guest/kernel.config` and build again.
- **The Docker socket is as powerful as you are.** A program that can use `~/.coble/docker.sock`
  can read and write every shared folder. Only your user can open it.

## Development

The targets are in the `Makefile`. `make test` needs nothing, `make test-engine` needs a running engine,
`test/launchd.sh` installs and removes one in a folder of its own, and `test/crash.sh` kills one
during heavy writes and checks its disk. `bench/compare.py` is the benchmark. The design, the
measurements and the reasons are in [docs/PLAN.md](docs/PLAN.md), the app's state in
[app/STATUS.md](app/STATUS.md).

## Licences

Coble is under the [Apache License 2.0](LICENSE). It contains or builds on:

| | Licence | Where |
|---|---|---|
| [libkrun](https://github.com/libkrun/libkrun) 2.0, partly changed | Apache-2.0, parts BSD-3-Clause | `vendor/`, with the changes in `patches/` |
| Linux 7.3, changed | GPL-2.0 | `guest/kernel.patch`, `guest/kernel.config` |
| [FEX](https://github.com/FEX-Emu/FEX), changed | MIT, linked with glibc (LGPL-2.1) | `guest/fex.patch` |
| Docker Engine, containerd, runc | Apache-2.0 | unchanged packages of Alpine Linux |
| Alpine Linux, QEMU, e2fsprogs and others | various, among them GPL-2.0 and GPL-3.0 | unchanged packages |

If you pass on a built Coble, the GPL and LGPL parts oblige you to offer their source code too:
the versions are pinned in `guest/Dockerfile`, and the changes are in this repository.

Coble is not affiliated with Docker, OrbStack or Apple. Their names are trademarks of their owners.
