# Coble desktop app: status

Rust + Tauri 2 in `src-tauri/` (its own workspace), plain HTML, CSS and ES modules in `ui/`. No bundler and no Node packages.

- Build: `make app` (engine first, then `app/bundle.sh`) makes `app/src-tauri/target/Coble.app`. The guest files have to be in `out/` (`make guest`).
- Checks without an engine: `cargo test` in `src-tauri`, `node --test app/test/text.test.mjs`.
- Checks in the running app, with a test engine of their own: `test/live/setup.sh <folder>`, then the scripts in that folder (below).

## How it works
- `docker.rs` engine API over the Unix socket, `engine.rs` state, events, start and stop, `files.rs` files in containers and volumes, `host.rs` build history, USB, links, `shell.rs` window, app menu, menu-bar icon, `main.rs` commands for the page, `probe.rs` debug builds only: lets a test drive the window.
- Looking uses `vm.sock`, which never wakes the engine. Only what the person asks for uses `docker.sock`.
- Closing the window ends the web view and WebKit's helper processes. The menu-bar icon stays.
- The page has only a temporary store. Last page, sidebar and window frame are in the app's normal settings (`defaults read dev.coble.app`).

## Verified in the running app
Started by launchd under a label of its own, with a stub in place of `coble up`. The rows with a script were run again on
2026-12-26, except for `t-logs.sh` and `t-distros.mjs`; those and what was done by hand are from 2026-12-23.

| What | How |
|---|---|
| Containers, volumes, images, networks, builds: lists, details, create, pull, delete | by hand in earlier sessions, `t-bulk.sh` |
| Deleting many at once: what comes into use while the question is open is kept, never forced | `t-bulk.sh` |
| Logs: 3 million lines, worst gap between two frames 25 ms, filter, times | `t-logs.sh` |
| Terminal: typing, one shell per container, ends with the window and with the app (both ways to quit) | `t-bulk.sh`, by hand |
| Machines: Alpine and Debian 13 through the dialog, stop, start, restart, clone, delete; the others stay | by hand |
| All nine distributions: the app's own setup commands, account, sudo, no failed service, names, stop | `t-distros.mjs` |
| Kubernetes: on, off, pods, services, node port from the Mac, DNS, local images, kubeconfig, `kubectl port-forward` | `t-k8s.sh` |
| Deleting the cluster: containers, files, mounts and unnamed volumes are gone, images and machines stay | `t-cluster.sh` |
| Engine sleeps by itself with the window open on any page; looking never wakes it; a `docker` command does | `t-idle.sh`, `t-sleep.sh` |
| Failed start says what failed; a second try works | by hand |
| Empty engine: every page | by hand |
| Devices with five USB devices | by hand |
| Every control has a name for VoiceOver, keyboard only, text contrast of at least 4.5 in light and dark | `t-names.js`, `t-keys.js`, `t-contrast.js` |
| Each page in light and dark, with and without content | screenshots |
| "Start Engine" (menu entry) with the real `coble up`, app in Applications: login item, Docker context, containers, port, Mac folder, amd64, sleep and wake; other contexts unchanged | by hand |
| Menu-bar menu: entries, open the right page, stop, restart, also without a window | entries from the log, actions called |

## Not verified
- "Save to Downloads" up to Finder: the copying has a test, showing the file in Finder was not run. Opening a port in the browser, "Show Engine Log".
- With VoiceOver itself. A Mac other than this one. Intel Macs and macOS before 26 are not supported.
- The menu-bar menu as a picture, only its text.

## Measured (release build, M1 Pro)
| | |
|---|---|
| Coble.app | 134 MB, of it Linux root image 104, kernel 22, app 4.7, engine 3.0 |
| From launch to a filled Containers list | 0.50 s (median of 14, on 23 December, before the new look) |
| Memory, window open | 94 to 103 MB, 110 MB after a visit to all pages (app and three WebKit processes) |
| Memory, window closed | 34 MB, one process |
| Processor while nothing happens | 0.07 % open, about 0.1 % closed |

## Needed from the engine: done
`coble up` waits for the socket, a login starts no VM (both in `test/launchd.sh`), and process 1 lives in the control
group `/init.scope`, so that k3s no longer moves the engine's own processes. A forced `docker rm` of the running cluster leaves the engine alone.

## Test scripts (`test/live/`)
`setup.sh <folder>` makes the test engine (own home folder, subnet 192.168.218, launchd label `dev.coble.apptest`) with example containers. In that folder: `bash t-bulk.sh` and the other `t-*.sh` tests start the app by themselves, `bash app.sh run t-keys.js` runs a script in the page, `node t-distros.mjs fedora-44` tries a distribution, `bash engine.sh off` ends it. They run in the background and never take the focus.
`demo.sh` fills the test engine with made-up projects and `shots.sh` takes the pictures of the README from it.
`icon/sprite.py` makes the icons in `ui/index.html` from Lucide.
