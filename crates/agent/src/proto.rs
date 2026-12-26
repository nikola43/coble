//! Host <-> guest contract, compiled into both binaries.
//!
//! Every channel is a vsock port that libkrun exposes on the host as a Unix socket.

/// Raw byte pipe to dockerd's socket.
pub const PORT_DOCKER: u32 = 2375;
/// One request line, one reply line: `containers`, `time <secs> <nanos>`, `poweroff`.
///
/// `exec <rows> <cols> <argc>` is followed by argc arguments that end in NUL, then by the command's
/// input. It runs in a terminal unless rows is 0. The reply is its output with each NUL doubled, and
/// at the end NUL, 1 and the exit status.
///
/// `names` is followed by lines about the running containers, see the agent's `names::set`.
/// `changes` is followed by the files that changed on the Mac, see `changes`.
/// `ls` and `cat` are followed by two lines, a folder and a path in it that cannot leave the folder.
/// They reply with `ok` and the entries or the content, or with `error: ...`.
pub const PORT_CTL: u32 = 2376;
/// First line is `ip:port` inside the guest, then a raw TCP stream. After `udp ip:port` packets follow
/// instead, in both directions, each with its length in front in two bytes.
pub const PORT_TCP: u32 = 2377;

/// Guest to host: first line is a port on the Mac's localhost. One byte comes back once that is
/// connected, then a raw TCP stream.
pub const PORT_HOST: u32 = 2379;

/// In the initramfs next to the agent: `share <tag> <options|-> <path>` per line.
pub const CONFIG_PATH: &str = "/config";
/// Guest to host, once: the guest is accepting connections. The host answers with the person's
/// `daemon.json`, or with nothing.
pub const PORT_UP: u32 = 2378;
