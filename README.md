<p align="center"><img src="docs/images/banner.svg" width="100%" alt="Coble: Linux containers on a Mac, in one small Rust process that is gone when you don't use it"></p>

<p align="center">
  <a href="LICENSE"><img alt="Licence: Apache 2.0" src="https://img.shields.io/badge/licence-Apache_2.0-0a7a81"></a>
  <img alt="Needs macOS 26 or later" src="https://img.shields.io/badge/macOS-26_or_later-0a7a81?logo=apple&logoColor=white">
  <img alt="Needs Apple silicon" src="https://img.shields.io/badge/Apple_silicon-only-0a7a81">
  <img alt="Written in Rust, app made with Tauri 2" src="https://img.shields.io/badge/Rust_+_Tauri_2-0a7a81?logo=rust&logoColor=white">
</p>

**Coble is a fast and very small Docker engine for the Mac, with a desktop app.** The `docker` and
`docker compose` commands, your images and your Compose files work as they are. The first `docker`
command starts a small Linux virtual machine in less than half a second. A minute after the last
container has stopped, it powers off again and uses no memory and no processor at all.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/containers-dark.png">
  <img src="docs/images/containers-light.png" alt="The Containers page of the app: a Compose project with five running services, next to it the processor, memory, network and disk use of one of them">
</picture>

| **0.43 s** | **250 MB** | **0** | **1.4×** |
|:---:|:---:|:---:|:---:|
| from powered off to a Docker that answers | all of it together, freshly started, with one nginx | megabytes and percent, a minute after the last container | as fast as OrbStack 2.3 at `docker run` and `docker compose up`, on the same Mac |

- **One process.** The virtual machine, its network, the files of your Mac and the Docker socket are one
  Rust program. No helper tools, no admin password, no kernel extension, no account.
- **Your files at full speed.** Reading, unpacking and copying in a folder of the Mac is faster than in
  OrbStack, and hot reload gets its events.
- **Names instead of ports.** `web.shop.coble.local` is the service `web` of the project `shop`, also
  when it publishes nothing.
- **Kubernetes** with one switch. It uses the images that you have just built.
- **Linux machines.** Debian, Ubuntu, Fedora and six more, each with its own init and your folders.
- **Images for amd64** run, too, most of them faster than in OrbStack.

## Compared with OrbStack

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/benchmark-dark.svg">
  <img src="docs/images/benchmark-light.svg" alt="Bar chart: time and memory of Coble in percent of OrbStack's. The same numbers are in the table below">
</picture>

Coble against OrbStack 2.3.0, taking turns on the same Mac (M1 Pro, 16 GB, macOS 27.0.1, 26 December
2026), both with 10 processors and a ceiling of 8 GB. Medians; the last column says who is faster or
needs less. OrbStack had its Kubernetes on, because that is how it is used here. Compose waits for health
checks: ten a second here, one a second in the rows called *article*.

<details>
<summary><b>All the numbers</b></summary>

| | Coble | OrbStack | |
|---|---:|---:|---|
| run --rm alpine true, ms | 111 | 152 | **1.4×** |
| the same with a published port, ms | 118 | 154 | **1.3×** |
| exec true, ms | 26 | 38 | **1.4×** |
| rm -f a running container, ms | 51 | 64 | **1.3×** |
| compose up --wait: web, cache, database, ms | 1,842 | 2,610 | **1.4×** |
| compose down -v, ms | 242 | 384 | **1.6×** |
| a folder of the Mac: extract_20k, ms | 2,590 | 3,520 | **1.4×** |
| a folder of the Mac: stat_20k, ms | 60 | 60 | same |
| a folder of the Mac: stat_20k_again, ms | 20 | 20 | same |
| a folder of the Mac: read_20k, ms | 1,130 | 1,590 | **1.4×** |
| a folder of the Mac: copy_20k, ms | 2,330 | 3,080 | **1.3×** |
| a folder of the Mac: delete_40k, ms | 2,830 | 2,500 | OrbStack 1.1× |
| a folder of the Mac: write_1g, ms | 630 | 710 | **1.1×** |
| a folder of the Mac: read_1g_cached, ms | 240 | 480 | **2.0×** |
| a volume: extract_20k, ms | 270 | 500 | **1.9×** |
| a volume: stat_20k, ms | 10 | 20 | same |
| a volume: stat_20k_again, ms | 20 | 10 | same |
| a volume: read_20k, ms | 870 | 870 | same |
| a volume: copy_20k, ms | 160 | 300 | **1.9×** |
| a volume: delete_40k, ms | 110 | 280 | **2.5×** |
| a volume: write_1g, ms | 510 | 700 | **1.4×** |
| a volume: read_1g_cached, ms | 160 | 180 | **1.1×** |
| article: extract_20k, ms | 2,400 | 2,980 | **1.2×** |
| article: find_20k, ms | 60 | 60 | same |
| article: delete_20k, ms | 1,300 | 1,150 | OrbStack 1.1× |
| article: write_1g, ms | 560 | 590 | **1.1×** |
| article: inside_extract_20k, ms | 310 | 510 | **1.6×** |
| article: inside_write_1g, ms | 570 | 820 | **1.4×** |
| article: compose up --wait: web, cache, database, ms | 2,415 | 3,667 | **1.5×** |
| article: compose down -v, ms | 255 | 632 | **2.5×** |
| article: PostgreSQL until healthy, ms | 1,135 | 2,161 | **1.9×** |
| Python loop, arm64, ms | 696 | 665 | same |
| Python loop, amd64, ms | 1,259 | 1,574 | **1.3×** |
| start Node for amd64, ms | 389 | 546 | **1.4×** |
| 200 tiny programs for amd64, ms | 949 | 710 | OrbStack 1.3× |
| PostgreSQL, clients: 1, queries/s | 47,630 | 54,793 | OrbStack 1.2× |
| PostgreSQL, clients: 16, queries/s | 212,848 | 173,393 | **1.2×** |
| PostgreSQL, clients: 64, queries/s | 211,157 | 167,539 | **1.3×** |
| Redis, clients: 1, requests/s | 147,541 | 167,286 | OrbStack 1.1× |
| Redis, clients: 50, requests/s | 329,920 | 268,270 | **1.2×** |
| download from a container, GB/s | 4.41 | 4.03 | **1.1×** |
| a small HTTP request, ms | 0.18 | 0.14 | OrbStack 1.3× |
| Kubernetes on in both: memory with one nginx after 120 s, MB | 739 | 892 | **1.2×** |
| Kubernetes on in both: CPU over the last minute of it, % | 13.3 | 9.0 | OrbStack 1.5× |

</details>

**Where OrbStack is ahead:** databases with a single client, starting many tiny programs for amd64,
deleting many files in a folder of the Mac, small web requests, and the processor at rest with Kubernetes on.
Since that measurement, a fix made the first look at many files of the Mac slower, because Coble no longer trusts
a name that may have changed: 20,000 files take about 0.12 s, 0.06 s with OrbStack. Looking again is as fast as before.
OrbStack 2.3.0 is a big step: with 2.2.5, three days earlier, `docker run` took 0.31 s on this Mac.


## And the others

[ComputingForGeeks](https://computingforgeeks.com/docker-desktop-vs-orbstack-vs-colima/) compared four engines
on an M4 with 24 GB. These are its tests, with its numbers of files and its health checks once a second. Mind the
**two different Macs**: the left half was measured on this M1 Pro, the right half is the article's.

| | **Coble** | OrbStack 2.3.0 | Docker Desktop | OrbStack 2.2.5 | Colima | Apple `container` |
|---|---:|---:|---:|---:|---:|---:|
| | M1 Pro | M1 Pro | M4 | M4 | M4 | M4 |
| Powered off until Docker answers | 0.43 s | – | 2.41 s | 1.68 s | 9.01 s | **0.38 s** |
| Powered off until a first container is done | **0.55 s** | – | 2.80 s | 3.02 s | 9.34 s | 1.67 s |
| `docker run --rm alpine true` | **0.11 s** | 0.15 s | 0.36 s | 1.22 s | 0.29 s | 1.28 s |
| Memory with one nginx after 2 minutes | **0.25 GB** | – | 2.9 GB | 1.0 GB | 2.2 GB | 0.3 GB |
| Compose: web, cache, database, until healthy | **2.4 s** | 3.7 s | 3.6 s | 12.9 to 19.4 s | 2.6 s | – |
| New PostgreSQL until healthy | **1.1 s** | 2.2 s | 1.8 s | 10.8 s | – | – |
| Unpack 20,000 files into a Mac folder | **2.4 s** | 3.0 s | 9.0 s | 3.4 s | 7.8 s | 7.5 s |
| `find` over them | 0.06 s | 0.06 s | 0.75 s | **0.04 s** | 0.10 s | 0.10 s |
| Delete them | 1.3 s | 1.2 s | 1.8 s | **0.9 s** | 1.4 s | 1.5 s |
| Write 1 GB to a Mac folder | **0.56 s** | 0.59 s | 1.65 s | 1.63 s | 1.62 s | 1.62 s |
| Write 1 GB inside a container | **0.57 s** | 0.82 s | 14.2 s | 14.6 s | 14.2 s | 14.7 s |
| amd64 against arm64, the same Python loop | **1.8×** as long | 2.4× | 2.3× | 2.2× | 2.1× to 11.6× | 2.2× |
| The app on disk | **128 MB** | 561 MB | 2.1 GB | 702 MB | 210 MB | 543 MB |

Apple's 0.38 s is only its API server; each container then starts a virtual machine of its own. The article's
Mac was a rented one with a network disk, which explains its slow writes.
This OrbStack was in use and not stopped, so there is no start time and no memory without Kubernetes for it.

`bench/compare.py` repeats all of this on your Mac. The method and more about the results are in
[docs/PLAN.md](docs/PLAN.md#6-results).


## The app

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/overview-dark.png">
  <img src="docs/images/overview-light.png" alt="The Overview page: use of processor, memory, network and disk, every running container by memory, and what takes up space">
</picture>

<table>
<tr><td width="50%" align="center"><picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/logs-dark.png">
  <img src="docs/images/logs-light.png" alt="Logs of a container">
</picture><br><b>Logs</b> that keep up with millions of lines</td>
<td width="50%" align="center"><picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/machine-dark.png">
  <img src="docs/images/machine-light.png" alt="A terminal in a Debian machine">
</picture><br><b>Linux machines</b> with a terminal</td></tr>
<tr><td width="50%" align="center"><picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/kubernetes-dark.png">
  <img src="docs/images/kubernetes-light.png" alt="Pods of the Kubernetes cluster">
</picture><br><b>Kubernetes:</b> pods and services</td>
<td width="50%" align="center"><picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/files-dark.png">
  <img src="docs/images/files-light.png" alt="Files in a volume">
</picture><br><b>Files</b> in volumes and containers</td></tr>
<tr><td width="50%" align="center"><picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/images-dark.png">
  <img src="docs/images/images-light.png" alt="Layers of an image">
</picture><br><b>Images</b> and what is in their layers</td>
<td width="50%" align="center"><picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/search-dark.png">
  <img src="docs/images/search-light.png" alt="The search over everything">
</picture><br><b>⌘K</b> finds and does everything</td></tr>
</table>

Every image and every machine has a flag of its own, made from its name, so you find it without reading.
The app stays in the menu bar and uses less than 40 MB while its window is closed. Looking around in it
never wakes the engine.

## Install

You need a Mac with Apple silicon, macOS 26 or later, and the `docker` command:
`brew install docker docker-compose`.

**Download** [the newest release](https://github.com/nikola43/coble/releases/latest), unpack it and move
`Coble.app` to Applications. It is not notarized by Apple yet, so macOS refuses to open it until you
run this once, if you trust it:

```sh
xattr -dr com.apple.quarantine /Applications/Coble.app
```

Then open it and press **Start Engine**. To update, quit the app, run
`/Applications/Coble.app/Contents/MacOS/coble down`, and replace it. Images and volumes stay.

**Or build it yourself.** For that you also need Rust and, for the first build only, any running Docker
engine (the Linux part is built in a container).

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

## How it works

```mermaid
flowchart TB
  cli["docker · docker compose · Coble.app"] --> socket["~/.coble/docker.sock<br>held by launchd: nothing runs until something connects"]
  socket --> coble
  subgraph coble["coble: one process on the Mac"]
    direction LR
    vmm["virtual machine monitor<br>(libkrun, Hypervisor.framework)"] ~~~ net["network and ports<br>(vmnet)"] ~~~ files["files of the Mac<br>(virtio-fs)"]
  end
  coble --> linux
  subgraph linux["Linux 7.3 in the virtual machine"]
    direction LR
    agent["coble-agent<br>first process"] --> docker["dockerd, containerd"] --> c["your containers"]
  end
```

Three things make most of the difference: requests for files are answered on the processor thread that made
them, the Linux kernel is [patched](guest/kernel.patch) for life in a virtual machine on Apple's processors,
and everything that isn't used goes back to macOS. [docs/PLAN.md](docs/PLAN.md) has every step with its
measured effect, and what was tried and dropped.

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
- A mounted folder that is **moved** on the Mac stays mounted where it went, so that a database does
  not lose its files on the way. One that was deleted (or put in the trash) and made again is replaced
  at once, but volumes that were mounted *inside* it are gone until the container restarts.
- A program that is already running can see a change of the Mac about 20 ms late with `stat`, or when
  the Mac swaps a whole folder for another: longer while the Mac is very busy, and up to a second for
  a file that a Mac program keeps open for writing. Apart from that, whoever opens a file gets what
  is in it now, and a program that starts sees everything that happened before.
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
| [crun](https://github.com/containers/crun), changed | GPL-2.0, its library and libseccomp LGPL-2.1 | `guest/crun.patch` |
| Docker Engine, containerd | Apache-2.0 | unchanged packages of Alpine Linux |
| Alpine Linux, QEMU, e2fsprogs and others | various, among them GPL-2.0 and GPL-3.0 | unchanged packages |

If you pass on a built Coble, the GPL and LGPL parts oblige you to offer their source code too:
the versions are pinned in `guest/Dockerfile`, and the changes are in this repository.

Coble is not affiliated with Docker, OrbStack or Apple. Their names are trademarks of their owners.
