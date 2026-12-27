# Coble: plan review and new plan

Coble runs Linux containers on a Mac in one small Rust process that disappears when idle.
This document reviews the original "Orbitd" roadmap and replaces it. Phases 0 to 5 of the new plan
are built and tested. Phase 6, the release, is open: it needs a Developer ID and a second Mac.

Evidence labels: **[tested]** ran on the development Mac (M1 Pro, 16 GB, macOS 27.0.1);
**[source]** read in the project's source or Apple's SDK headers; **[theirs]** a vendor's or
author's own figure, not reproduced here.

## 1. Review of the original plan

### Keep

- Let `dockerd` and `containerd` run containers. Compose and every Docker tool then work on day one.
- A static Rust agent as the guest's first process.
- An engine that works without the UI.
- A public benchmark script, and plain wording about the shared-kernel security boundary.

### Change

| # | Original | Problem | Now |
|---|---|---|---|
| 1 | "Rust-first" is the wedge | Taken. [Kiri](https://github.com/libracoder/kiri) (18.8k stars), [ArcBox](https://github.com/arcboxlabs/arcbox) and [berth](https://github.com/adrianodias8/berth) are open-source Rust alternatives, and Apple ships [`container`](https://github.com/apple/container/releases) | Compete on measured idle cost, start time and file speed |
| 2 | `orbctl`, "Orbitd", `*.orb-clone.local` | `orbctl` is OrbStack's own command, so the two would overwrite each other, and the names lean on its brand | `coble`, with its own look |
| 3 | Swift host on Virtualization.framework | Two languages, and its memory balloon only does manual resizes **[source]**. Freed memory stays with the VM; berth lists this as a limit | [libkrun 2.0](https://github.com/libkrun/libkrun), a Rust VMM crate on Hypervisor.framework |
| 4 | smoltcp or tun networking | A TCP stack to write and debug | Apple's vmnet, which works without root on macOS 26+ given one entitlement **[tested]** |
| 5 | "VirtioFS avoids bottlenecks" | Apple's VirtioFS *is* the bottleneck: 20,000 small files take 7.5 s against about 2.3 s on OrbStack **[theirs: berth]** | virtio-fs requests served on the CPU thread that made them, with no wake-up |
| 6 | gRPC (tonic) | A schema, a code generator and an HTTP/2 stack for four messages | A few vsock ports and one-line requests |
| 7 | Cold boot under 5 s | OrbStack takes 1.7 s on an M4 **[theirs: [ComputingForGeeks](https://computingforgeeks.com/docker-desktop-vs-orbstack-vs-colima/)]** | Under 1 s |
| 8 | Benchmarks in weeks 9–10 | "Faster" cannot be added at the end | The benchmark script comes first and gates every phase |
| 9 | Linux and Windows hosts | Three products | macOS 26+ on Apple silicon only |
| 10 | SwiftUI, GPUI or egui | | Tauri, as a separate app. The engine never depends on it, and its web view exists only while the window is open |

### Missing from the original

- **Idle behaviour.** Most of a laptop's day is idle. The best idle cost is no process at all.
- **Returning memory and disk space** to macOS after a big build.
- **File-change events.** Without them, hot reload in containers silently stops working.
- **Clock correction** after the Mac sleeps.
- **The Docker socket is root on every shared folder.** It must be private to the user.
- **`host.docker.internal`**, which many Compose files depend on.

### Not done, on purpose

OrbStack's [terms](https://docs.orbstack.dev/legal/terms) (section 2c) forbid reverse engineering,
decompiling and disassembly. Coble is built from public APIs and open-source code. OrbStack is only
measured from outside, through its normal commands.

## 2. Architecture

```
 docker CLI ──► ~/.coble/docker.sock      held by launchd: nothing runs until something connects
                       │
 ┌─────────────────────▼──── coble (one process) ────────────────────┐
 │ socket and port forwarding · vmnet · libkrun VMM · virtio-fs       │
 └──────┬──────────────┬──────────────┬──────────────┬────────────────┘
      vsock        virtio-net     virtio-fs      virtio-blk
 ┌──────▼──────────────▼──────────────▼──────────────▼────────────────┐
 │ Linux 7.3 · coble-agent (first process) · containerd · dockerd      │
 └─────────────────────────────────────────────────────────────────────┘
```

When there has been no container and no client for 60 seconds, the guest powers off and the process
exits. The next `docker` command starts it again.

| Layer | Choice | Why |
|---|---|---|
| VMM | `libkrun` 2.0 crate | Rust, Apache-2.0, returns freed guest memory to macOS **[source]** |
| Kernel | libkrun's Linux 7.3 tree with [our patch](../guest/kernel.patch). Common features built in, rare ones as modules | Carries the driver half of the fast virtio-fs path, and x86 memory order for amd64 programs |
| Guest root | Alpine packages in a read-only EROFS image | Small; a restart always gives a clean system |
| Agent | Rust, static, 0.6 MB, embedded in the host binary | Host and guest can never be different versions |
| Engine | dockerd 29 with nftables | Full compatibility, no iptables |
| amd64 programs | [FEX](https://github.com/FEX-Emu/FEX) with [our patch](../guest/fex.patch), QEMU as a fallback | Apple's Rosetta only works inside Virtualization.framework |
| Network | vmnet with segmentation offload | No root, no userspace TCP |
| Start on demand | launchd socket activation | Built into macOS; replaces a supervisor process |
| UI | Tauri 2, plain HTML/JS | No bundler and no framework to load |

### Files that both sides change

Linux remembers what it learned about the Mac's folders, and macOS reports changes to them. But it
does so 10 ms late at best, and with all processors busy up to half a second. These rules make up for
it:

- **Whoever opens a file gets what is in it now**, also if the Mac has put another file in its place.
  Linux asks for the file's state at every open, and looks the name up again if someone else changed
  it. `chmod`, `touch`, `truncate` and `ln` ask the same way.
- **A program that starts sees everything that happened before**, down to `stat` and to folders that
  were swapped. With each request to Docker, Linux begins to doubt what it knows and asks the Mac
  again for what is used. Coble then renames a file of its own. It comes last in the same stream of
  reports, and when it is there, the doubt ends. Nothing has to wait for that.
- **A program that already runs** can still see the old state in `stat`, or an old folder under a name
  that now belongs to another, until macOS has reported it.
- **A name counts only together with its date.** macOS finds a file by its name first and reads its
  date after that. If someone renames the file in between, the answer is the old name with the new
  date, and Linux, which goes by dates, would keep the wrong name for good. (Two programs that do
  nothing else meet this in 8 of 10 renames.) So Coble asks twice about a file that changed within
  the last two seconds, and Linux may keep the name only if both answers are the same.
- **A mount shows what is at its path now.** On Linux, a mount belongs to one file or folder, and
  goes on with it when others put a new one in its place. But most editors replace a file when they
  save, and builds delete their folder and make it again. Here the mount remembers its path and moves
  on to the new file or folder, together with the programs that watch it or are in it. A folder that
  was only moved away stays mounted, since a database may be using it. A symlink is never followed:
  otherwise a container could put one there and get out of its folder.
- **Whoever has a file open keeps it** when the Mac replaces or deletes it, as on Linux. A small file
  that is cached as a whole is opened without asking the Mac, so the Mac opens it before its cached
  pages are dropped. If it is already gone there, the pages stay.
- **A program that watches files** (hot reload) is told of every change once. That also holds if
  another program looks at the changed file before macOS has reported it, if only single files are
  watched and not their folder, and after a rest, when Linux throws unused names out of its memory:
  the names of watched files stay.

`test/bothsides.py` checks what programs find, with thousands of random edits from both sides,
`test/events.py` what they are told, with 2,640 changes, most of them while another program reads
everything, and `test/replaced.py` what becomes of mounts. `make test-engine` runs three of the first
and one of each other at the same time: that found what each of them alone did not.

### What this costs

- **No Rosetta.** FEX does its job here. It needed more than ten fixes before Go, .NET, MySQL 5.7 and
  Chrome ran. It is faster than OrbStack at computing and at starting Node, and slower at starting
  many tiny programs.
- **libkrun 2.0 is new**, and its fast virtio-fs path is marked experimental. Two of its crates are
  changed and kept in `vendor/`; `make patches` writes the changes out for a move to a newer release.
- **macOS 15 and older** are out: vmnet needs root there. (The next version was called 26.)
- **No BTF and kprobes** in the kernel, to keep it small. `bpftrace`, Cilium and Tetragon need them.

## 3. Phases

Each phase ends when its measurements pass, not on a date.

| Phase | Delivers | Done when | State |
|---|---|---|---|
| 0. Baseline | `bench/`, run against OrbStack on the same Mac | Repeat runs agree | done |
| 1. Engine | VM, agent, dockerd, Docker socket | Stopped to `docker version` in under 1 s | done, about 0.5 s |
| 2. Everyday use | Networking, published ports, sleep and wake | Compose stack works; idle is 0 MB | done |
| 3. Files | Bind mounts, change events, disk space returned | 20,000-file test within 10 % of OrbStack, or better | done |
| 4. App | Tauri tray and window | Closing the window frees its memory | done |
| 5. Parity | `*.coble.local`, `host.docker.internal`, Linux machines, Kubernetes, amd64 | Each works without root | done |
| 6. Release | Developer ID signing, notarization, Homebrew, updates | Clean install on a second Mac | open |

After that, in this order: send the libkrun, kernel and FEX changes upstream (every fix that lands
there is one less to carry), BTF for the eBPF tools, USB devices in containers.

## 4. Risks

| Risk | Response |
|---|---|
| Data loss in the disk image | Only a blank disk is formatted, and flushes reach the drive. One engine locks the disk: two of them destroyed a test disk before that. An error stops Linux at once, and the next start repairs the file system. Tested by killing the engine during heavy writes, with a full check of the disk each time (`test/crash.sh`) |
| libkrun bugs | Pin the version, keep our use small, send fixes upstream |
| A subnet clash with a VPN | The subnet is a setting, and the error message says so |
| Licences | GPL-2.0 for the kernel, LGPL for the libraries in FEX: publish the exact source tags, configuration and patches with each release |
| A rival is already faster at something | Say so in the README, with numbers |

## 5. What made it fast

All **[tested]** on the development Mac.

| What was found | What it does now | Effect |
|---|---|---|
| Every file request woke another thread on the Mac | The request is served on the processor thread that made it | Open, read and close of a file on the Mac: 9 µs, OrbStack 21 µs |
| macOS charges a page of guest memory twice once the Mac has touched it too | Guest memory is purgeable, which is charged once | After file work Activity Monitor shows what is used, not up to twice as much |
| Free memory went back to macOS in blocks of 2 MB. After work with many files, 150 MB of it lay between pages in use | Blocks of 512 KB, which costs 11 ms at the start | A minute after such work: 510 MB instead of 660 |
| Asked to pull all free memory together, Linux gives up at the first larger piece of a cached file that finds no place | It goes on with the next one | With 1 GB of files in use, 60 MB stay in pieces too small to give back, instead of 110 |
| Linux sets up 64 bytes of bookkeeping for every 4 KB of memory at the start: 128 MB for 8 GB, used or not | It does so when the memory is needed, 128 MB at a time | 120 MB less, and 0.09 s less to start |
| Files stayed in Linux's memory for five minutes after the last work, and the Mac has them in its own memory anyway | One minute | The first command after a rest is not slower |
| macOS's allocator keeps large buffers that the engine has freed | Its cache is off for the engine (`MallocLargeCache=0`) | 35 MB less after file work, no test slower |
| Each process switch in Linux read and wrote a register that only the hypervisor may touch | It is written only when the two processes need different values | 2.4 µs less per switch |
| Linux wakes a waiting process on another, sleeping processor. In a VM that is a trip through macOS | If the waker is about to sleep itself, it leaves its own processor to the other | PostgreSQL with one client: 48,000 instead of 17,000 queries per second |
| With ten busy processors two of them run on the Mac's slow cores, and hold everybody up when they own a lock | Woken processes stay on as many processors as there are fast cores. New ones and load balancing use all | PostgreSQL with 32 clients: up to twice as many queries |
| An M1 core only predicts the way back out of about 49 nested calls, and Linux goes deeper | Kernel built with `-O3` and tail calls | Wrong predictions after a call: from 12.4 % of the samples to 1.7 % |
| Accounting that no command of Docker shows | Off (`psi`, kernel memory per container, some statistics) | 3 to 10 % on small requests |
| The kernel offered its clock in a form that musl before 1.2.6 cannot find: Alpine up to 3.23, most static Rust programs | It offers the older form too | Reading the clock takes such a program 20 ns instead of 200. Redis with one client: 6 % more requests |
| Kubernetes on one node had a cache in front of a database in the same process, a tunnel to the kubelet next door and a second way to install charts. Docker looked up the name of each pod's helper image through eight platforms, twice a second | They are off, and the name stands for one platform | Processor at rest with four pods: 16 % of a core instead of 19 |
| FEX translated every branch it could see before a program ran, a third of it more than once, and threw everything away when 16 MB were full | It stops looking after 70 instructions and at code it knows, and its buffer has the full size at once | Node for amd64 starts and gcc compiles in half the time, Python starts a fifth faster |
| Docker starts each container and each `exec` through runc, and a Go program needs a while to get going | crun, which does the same in C, as one static file. Three of its messages were changed to the ones Docker looks for | `docker run`: 122 ms instead of 141. `docker exec`: 28 instead of 40 |
| Data on its way to the disk went through the Mac's own cache first, so the Mac held it twice and wrote it later | From 64 KB on it goes past that cache, straight out of guest memory, on two to eight threads | 1 GB into a volume, safely on the disk: 0.39 s instead of 0.79 |
| Programs got their memory in pages of 4 KB | Pieces of 16 KB, the size of the Mac's own pages | A quarter of the page faults, no more memory |
| With Kubernetes on, the memory given back after a minute's rest returned at once: each missing page of a program brought up to 8 MB around it along | At rest only 16 KB around it are read. When work begins, it is 8 MB again, because programs start twice as fast with it. What returned nevertheless is not given back again | A cluster at rest with one nginx: 790 MB instead of 1,080, and a quarter less energy |
| Docker's own programs lay in the image in packed blocks of 64 KB, and running them kept 64 KB for each page in use | Blocks of 16 KB | 11 MB less, for 2 MB more on the disk |
| Removing a container's network makes the kernel wait twice until every processor has passed a safe point, and it first looked after 3 ms | It looks at once | `docker rm -f` of a running container: 50 ms instead of 67 |
| In a network with IPv6, macOS asks for an IPv6 address of `web.coble.local` as well, and waits 5 s because nobody has one | The name has its IPv4 address in both spellings | A container opens by its name after 10 ms instead of 5 s |
| Linux keeps what it knows about a folder of the Mac only while the Mac reports changes to it. The working folder of a container was entered before that began, and stayed unknown | It is recognised by its path later on | Looking at 20,000 files there a second time: 20 ms instead of 60 |
| The kubelet asks Docker for all containers and images several times a second, and Docker works out the answer each time | The agent repeats Docker's last answer until Docker reports a change | Processor at rest with a cluster: 10 to 13 % of a core instead of 26, with the two rows above |

Tried and dropped, because it gained nothing: Clang with link-time optimisation, a kernel built with
recorded profiles, a kernel with 16 KB pages throughout, adding memory while running, polling while idle,
fewer virtual processors, switching some of them off at rest, packing work onto few of them, later timers,
answering small disk reads on the processor's own thread, telling Linux that its disk is an SSD, recorded profiles
for FEX, OrbStack's boot arguments, larger blocks in the
kernel's own page tables (`rodata=noalias`: 17 % more for PostgreSQL with 16 clients, 3 to 6 % less elsewhere).

**Measuring energy** needs an engine that launchd started, as it does for the installed app. macOS places
threads by the group their process belongs to: started from a terminal, the engine shares the terminal's
group, runs on the fast cores and uses five times as much.

**A hole that was closed:** the translator of a setuid program runs with root's rights, and both FEX and QEMU take
orders from variables that whoever starts the program can set. In a container for amd64, any user could have a file
written as root, and with FEX run any other program as root. In Coble neither of them listens to such variables
(`guest/fex.patch`, `guest/Dockerfile`, test in `test/amd64.sh`).

**A trade-off:** the kernel does not use pointer authentication, and neither does OrbStack's. Changing
the keys takes 32 ns at every system call, a fifth of the small ones; without it Redis answers 5 to
8 % more requests. In return the kernel lies at another address at every start (KASLR), which costs
up to 2 %. Before that it always lay at the same one. With check values on the stack as well
(`STACKPROTECTOR_STRONG`) the gain would be gone.

## 6. Results

`bench/compare.py`, on the evening of 26 December 2026: M1 Pro (8 fast and 2 slow cores), 16 GB, macOS
27.0.1, mains power, the Mac in use (load 4 to 14). Coble and OrbStack 2.3.0, both with Docker 29.10.2,
10 processors and a ceiling of 8 GB. Coble was told not to power off between the tests. The engines take
turns within each round, and the file tests count in steps of 10 ms. Medians of 5 rounds, 15 for the
Python loops, 3 for the two rows with Kubernetes. Compose waits for health checks, ten a second, and one
a second in the rows called "article".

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

- **Memory at rest.** Coble alone with one nginx: 250 MB after two minutes, and 1 % of a core. This OrbStack
  is in daily use with Kubernetes on, so it was neither changed nor restarted, and there is no such number for
  it. The last two rows compare like with like: one nginx and a cluster without other pods in both. OrbStack
  had been running for 20 hours, Coble for less than one. Its memory needs some minutes to settle: the three
  values were 940, 739 and 710 MB, OrbStack's 892, 895 and 884.
- **Energy at rest** with Kubernetes on, over four minutes: 19 mW against OrbStack's 10. Of Coble's 13 % of a
  core, 7 are k3s, 1.3 containerd and 1.2 Docker. The rest is the virtual machine waking up for them.
- **Where OrbStack is ahead:** that; PostgreSQL and Redis with one client, 12 to 15 %, spread over many
  places in the kernel; 200 tiny programs for amd64, because FEX translates each of them anew; a small web
  request, 0.04 ms; and deleting many files in a folder of the Mac, about 13 %. Of that time, 80 % is
  macOS's own `unlink`.
- **Timers.** A program that sleeps for 0.4 ms sleeps 0.8 ms in Coble and 2.8 ms in OrbStack (2.2.5).
- **Cold start** (Coble only, 7 rounds): 0.43 s until `docker info` answers, 0.55 s until a first
  container has run. For OrbStack the test would have stopped containers in use.
  `bench/compare.py --cold orbstack cold` measures it.
- **On the disk:** Coble.app has 128 MB, OrbStack.app 561.
- **OrbStack 2.3.0 is much faster than 2.2.5**, which this Mac had until 23 December: `docker run` 152 ms
  instead of 307, `docker exec` 38 instead of 59, 1 GB into a volume 0.70 s instead of 1.65, and with
  Kubernetes 0.9 GB instead of 3.6. The first version of this table showed Coble twice as fast at many
  things. That lead is gone.

### The article, checked

[ComputingForGeeks](https://computingforgeeks.com/docker-desktop-vs-orbstack-vs-colima/) compared
Docker Desktop, OrbStack, Colima and Apple's `container` on an M4 with 24 GB. Its tests are part of
`bench/compare.py`, and the [README](../README.md#and-the-others) has all its engines next to Coble. What this
Mac said on 23 December about its figures for OrbStack 2.2.5:

| | Article | Here | |
|---|---:|---:|---|
| Unpack 20,000 files into a Mac folder | 3.42 s | 3.32 s | about the same |
| `docker run --rm alpine true` | 1.22 s | 0.31 s | not confirmed |
| Compose stack until healthy | 19.4 s, 12.9 repeated | 3.7 s | not confirmed. OrbStack 2.3.0: 3.7 s, Coble: 2.4 s |
| Memory with one nginx | 1.0 GB | 3.6 GB | not comparable: here with Kubernetes, after 20 hours |
| amd64 against arm64, the same Python loop | 2.2 × as long | 2.2 × as long | confirmed. Coble: 1.8 × |

## 7. The two tools

- **REA** reads finished programs. On OrbStack that is what its terms forbid, so it was only used on
  Coble's own output. It reads the complete configuration out of the kernel image, which showed that
  any program could load BPF code where a container's system call filter is off: now only root can.
  Its check for build paths led to the user name of whoever builds Coble in every program: now it
  stays out.
- **rust-anything** ports source code to Rust with recorded cases as proof. OrbStack's source isn't
  public, and every other part existed as a Rust crate or runs inside Linux, so there was nothing to
  port. It was not used.

## Sources

Vendors and projects: [OrbStack architecture](https://docs.orbstack.dev/architecture),
[its benchmarks](https://docs.orbstack.dev/benchmarks), [its fast file system](https://orbstack.dev/blog/fast-filesystem),
[its terms](https://docs.orbstack.dev/legal/terms),
[Docker VMM](https://docker.com/blog/announcing-docker-vmm),
[Apple container releases](https://github.com/apple/container/releases),
[Apple on vmnet and containers, WWDC26](https://developer.apple.com/videos/play/wwdc2026/224/),
[Rosetta in Linux VMs](https://developer.apple.com/tutorials/data/documentation/virtualization/running-intel-binaries-in-linux-vms.md),
[Kiri](https://github.com/libracoder/kiri) and [its comparison](https://runkiri.com/blog/posts/kiri-vs-orbstack/),
[ArcBox](https://github.com/arcboxlabs/arcbox), [berth](https://github.com/adrianodias8/berth).

Building blocks: [libkrun](https://github.com/libkrun/libkrun) and
[its kernel](https://github.com/libkrun/libkrunfw), [vmnet-helper](https://github.com/nirs/vmnet-helper),
[Tauri 2.13](https://v2.tauri.app/release/tauri/v2.13.0/),
[Docker's kernel check](https://github.com/moby/moby/blob/master/contrib/check-config.sh),
[binfmt_misc](https://docs.kernel.org/admin-guide/binfmt-misc.html),
[FEX](https://github.com/FEX-Emu/FEX) with its issues
[5810](https://github.com/FEX-Emu/FEX/issues/5810), [5901](https://github.com/FEX-Emu/FEX/issues/5901),
[6161](https://github.com/FEX-Emu/FEX/issues/6161) and [5115](https://github.com/FEX-Emu/FEX/issues/5115),
[Podman on FEX](https://github.com/containers/podman/discussions/28549).

Measurements by others: [ComputingForGeeks](https://computingforgeeks.com/docker-desktop-vs-orbstack-vs-colima/),
[DDEV](https://ddev.com/blog/docker-performance), [Apple container 1.0](https://tech.grahammiranda.com/apple-container-1-0/).
