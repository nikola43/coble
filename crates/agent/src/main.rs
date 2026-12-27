//! Guest PID 1. Boots from an initramfs, turns the VM into a container host and bridges vsock
//! to the engine. Linux only: the host binary embeds the cross-compiled result.

mod kubelet;
mod names;
mod proto;

use proto::*;
use std::{
    collections::BTreeMap,
    ffi::{CString, OsStr},
    fs::{self, File},
    io::{self, BufRead, BufReader, Read, Write},
    net::{Shutdown, TcpStream, UdpSocket},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::{ffi::OsStrExt, fs::MetadataExt, net::UnixStream, process::CommandExt},
    },
    path::Path,
    process::Command,
    ptr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering::Relaxed},
        mpsc::{Sender, channel},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const DOCKER_SOCK: &str = "/run/docker.sock";
const CONTAINERD_SOCK: &str = "/run/containerd/containerd.sock";
const DATA_DISK: &str = "/dev/vdb";

static DOCKERD: AtomicI32 = AtomicI32::new(0);
static CONTAINERD: AtomicI32 = AtomicI32::new(0);
static STOPPING: AtomicBool = AtomicBool::new(false);
/// The commands of `exec` that run. PID 1 collects every exit status, so it passes theirs on.
static EXITS: Mutex<BTreeMap<i32, Sender<i32>>> = Mutex::new(BTreeMap::new());

const PATH: &str = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";

fn main() {
    if std::env::args()
        .next()
        .is_some_and(|name| name.ends_with("/socat"))
    {
        return socat();
    }
    // SAFETY: no other thread exists yet. The kernel starts PID 1 without a PATH.
    unsafe { std::env::set_var("PATH", PATH) };
    // PID 1 exiting panics the kernel, and `panic=-1` turns that into a VM exit the host reports.
    if let Err(e) = boot() {
        eprintln!("coble-agent: boot failed: {e}");
        std::process::exit(1);
    }
    serve(PORT_DOCKER, docker);
    serve(PORT_TCP, tcp);
    serve(PORT_CTL, |s| {
        if let Err(e) = ctl(s) {
            eprintln!("coble-agent: ctl: {e}");
        }
    });
    // Tells the host its connections will be answered from now on, even though dockerd is still
    // starting: `docker` holds them until the engine's socket appears. The answer is the person's
    // own settings for Docker, mostly none.
    let mut settings = Vec::new();
    let _ = vsock_connect(PORT_UP).and_then(|host| File::from(host).read_to_end(&mut settings));
    log("listening");
    if let Err(e) = engine(&settings) {
        eprintln!("coble-agent: engine: {e}");
        std::process::exit(1);
    }
    thread::spawn(trim);
    reap()
}

fn log(what: &str) {
    let up = fs::read_to_string("/proc/uptime").unwrap_or_default();
    println!(
        "coble-agent: [{}s] {what}",
        up.split(' ').next().unwrap_or("?")
    );
}

// ---------------------------------------------------------------------------------------------
// Boot

/// `kubectl port-forward` ends in `socat - TCP4:localhost:80`, run in the network of the pod. The image of
/// k3s has no such program, so the app mounts this one there under that name.
fn socat() {
    let target = std::env::args().nth(2).unwrap_or_default();
    let port = target.rsplit(':').next().and_then(|p| p.parse().ok());
    let run = || -> io::Result<()> {
        let port: u16 = port.ok_or(io::ErrorKind::InvalidInput)?;
        let program = TcpStream::connect(("127.0.0.1", port))?;
        let mut there = program.try_clone()?;
        thread::spawn(move || {
            let _ = io::copy(&mut io::stdin().lock(), &mut there);
            let _ = there.shutdown(Shutdown::Write);
        });
        io::copy(&mut &program, &mut io::stdout().lock()).map(drop)
    };
    if let Err(e) = run() {
        eprintln!("{target}: {e}");
        std::process::exit(1);
    }
}

fn boot() -> io::Result<()> {
    mount("devtmpfs", "/dev", "devtmpfs", 0, "")?;
    mount("proc", "/proc", "proc", 0, "")?;
    let config = fs::read_to_string(CONFIG_PATH)?;

    // The image is read-only; writes land in a tmpfs overlay, so a restart resets the system.
    mount("/dev/vda", "/lower", "erofs", libc::MS_RDONLY, "")?;
    mount("tmpfs", "/rw", "tmpfs", 0, "mode=0755")?;
    fs::create_dir_all("/rw/up")?;
    fs::create_dir_all("/rw/work")?;
    mount(
        "overlay",
        "/new",
        "overlay",
        0,
        "lowerdir=/lower,upperdir=/rw/up,workdir=/rw/work",
    )?;
    // Here is this program, `init`, for a container that needs it: see `socat`.
    mount("/", "/new/usr/libexec/coble", "", libc::MS_BIND, "")?;
    mount("/dev", "/new/dev", "", libc::MS_MOVE, "")?;
    mount("/proc", "/new/proc", "", libc::MS_MOVE, "")?;
    std::env::set_current_dir("/new")?;
    mount(".", "/", "", libc::MS_MOVE, "")?;
    std::os::unix::fs::chroot(".")?;
    std::env::set_current_dir("/")?;

    // The kernel leaves these to the programs that come after it.
    for (name, open) in [
        ("fd", ""),
        ("stdin", "/0"),
        ("stdout", "/1"),
        ("stderr", "/2"),
    ] {
        std::os::unix::fs::symlink(format!("/proc/self/fd{open}"), format!("/dev/{name}"))?;
    }

    // Bind-propagation options in containers need a shared root.
    mount("", "/", "", libc::MS_REC | libc::MS_SHARED, "")?;
    for (src, dst, data) in [
        ("sysfs", "/sys", ""),
        (
            "cgroup2",
            "/sys/fs/cgroup",
            "nsdelegate,memory_recursiveprot",
        ),
        ("bpf", "/sys/fs/bpf", ""),
        ("devpts", "/dev/pts", "mode=0620,ptmxmode=0666"),
        ("tmpfs", "/dev/shm", "mode=1777"),
        ("mqueue", "/dev/mqueue", ""),
        ("tmpfs", "/run", "mode=0755"),
        ("tmpfs", "/tmp", "mode=1777"),
        ("binfmt_misc", "/proc/sys/fs/binfmt_misc", ""),
    ] {
        mount(src, dst, src, 0, data)?;
    }

    // cgroup v2 only delegates controllers from a group that has no processes of its own. By this
    // name k3s in a container knows it for the group of process 1 and leaves Docker in it.
    fs::create_dir_all("/sys/fs/cgroup/init.scope")?;
    fs::write("/sys/fs/cgroup/init.scope/cgroup.procs", "0")?;
    fs::write(
        "/sys/fs/cgroup/cgroup.subtree_control",
        "+cpu +cpuset +io +memory +pids",
    )?;

    for (key, value) in [
        ("net/ipv4/ip_forward", "1"),
        ("net/ipv6/conf/all/forwarding", "1"),
        ("net/ipv6/conf/eth0/accept_ra", "2"), // forwarding would otherwise turn RAs off
        ("net/ipv4/ip_unprivileged_port_start", "0"),
        ("net/ipv4/ping_group_range", "0 2147483647"),
        ("vm/overcommit_memory", "1"),
        ("vm/max_map_count", "1048576"),
        // Each CPU keeps free pages that never go back to the Mac: 1 MB, instead of up to 6.
        ("vm/percpu_pagelist_high_fraction", "1000000"),
        ("fs/inotify/max_user_watches", "1048576"),
        ("fs/inotify/max_user_instances", "8192"),
        ("kernel/keys/maxkeys", "2000"), // each container of the same user takes one
        ("kernel/keys/maxbytes", "2000000"),
        ("kernel/panic_on_oops", "1"),
    ] {
        soft(key, fs::write(format!("/proc/sys/{key}"), value));
    }
    // Containers inherit these. Databases want many files; a soft limit in the millions makes
    // programs that close every possible descriptor crawl.
    for (what, resource, soft_limit, hard_limit) in [
        ("nofile", libc::RLIMIT_NOFILE, 65536, 1048576),
        (
            "memlock",
            libc::RLIMIT_MEMLOCK,
            libc::RLIM_INFINITY,
            libc::RLIM_INFINITY,
        ),
    ] {
        let limit = libc::rlimit {
            rlim_cur: soft_limit,
            rlim_max: hard_limit,
        };
        // SAFETY: `limit` is a valid rlimit that outlives the call.
        let r = unsafe { libc::setrlimit(resource, &limit) };
        let failed = io::Error::last_os_error;
        soft(what, if r == 0 { Ok(()) } else { Err(failed()) });
    }
    for (key, value) in [
        // Namespace teardown waits for RCU grace periods; expediting them is most of `docker run`.
        ("kernel/rcu_expedited", "1"),
        // Taking down a container's network also waits for two ordinary ones. They look right away whether all
        // processors are done, not after three ticks: `docker rm -f` takes 17 ms less.
        ("module/rcutree/parameters/jiffies_till_first_fqs", "0"),
        ("module/rcutree/parameters/jiffies_till_next_fqs", "1"),
        // The Mac puts the disks' work in order.
        ("block/vda/queue/scheduler", "none"),
        ("block/vdb/queue/scheduler", "none"),
        // Memory comes in pieces as large as the Mac's pages, see `thp_anon` in vm.rs. To look for what could still be
        // put together costs more than it gives, so that never happens.
        (
            "kernel/mm/transparent_hugepage/khugepaged/scan_sleep_millisecs",
            "4000000000",
        ),
    ] {
        soft(key, fs::write(format!("/sys/{key}"), value));
    }
    // amd64 images. F keeps the interpreter open, so containers don't need it in their rootfs.
    let emulator = match config.lines().any(|l| l == "amd64 qemu") {
        true => "qemu-x86_64",
        false => "FEX",
    };
    // The start of an ELF file for x86-64, and which of its bits count.
    let elf = r"\x7fELF\x02\x01\x01\x00\x00\x00\x00\x00\x00\x00\x00\x00\x02\x00\x3e\x00";
    let mask = r"\xff\xff\xff\xff\xff\xfe\xfe\x00\x00\x00\x00\xff\xff\xff\xff\xff\xfe\xff\xff\xff";
    let line = format!(":amd64:M::{elf}:{mask}:/usr/bin/{emulator}:FPOC");
    soft(
        "binfmt",
        fs::write("/proc/sys/fs/binfmt_misc/register", line),
    );

    // `ip=` on the kernel command line configured eth0 and left the Mac's address here.
    fs::copy("/proc/net/pnp", "/etc/resolv.conf")?;
    let mac = fs::read_to_string("/etc/resolv.conf")?;
    let mac = mac.lines().find_map(|l| l.strip_prefix("nameserver "));
    if let Some(Ok(mac)) = mac.map(|ip| ip.trim().parse()) {
        soft("names", names::start(mac));
        log("names");
    }
    fs::write("/etc/hosts", "127.0.0.1 localhost coble\n::1 localhost\n")?;

    mount_data()?;
    for line in config.lines() {
        if let Some(rest) = line.strip_prefix("share ") {
            let mut f = rest.splitn(3, ' ');
            let (tag, opts, path) = (f.next(), f.next(), f.next());
            if let (Some(tag), Some(opts), Some(path)) = (tag, opts, path) {
                mount(
                    tag,
                    path,
                    "virtiofs",
                    libc::MS_NOATIME | libc::MS_NOSUID | libc::MS_NODEV,
                    opts.trim_matches('-'),
                )?;
                // On a Mac, /tmp and /var are links into /private, and people mount either name.
                if let Some(link) = path.strip_prefix("/private") {
                    mount(path, link, "", libc::MS_BIND, "")?;
                }
            }
        }
    }
    log("mounted");
    Ok(())
}

fn mount_data() -> io::Result<()> {
    let mut head = vec![0u8; 1 << 20];
    File::open(DATA_DISK)?.read_exact(&mut head)?;
    let is_ext4 = head[1080..1082] == [0x53, 0xef];
    if !is_ext4 {
        // Every image and volume lives here: only format a disk that is provably blank.
        if head.iter().any(|b| *b != 0) {
            return Err(io::Error::other(
                "data disk has an unknown format, not touching it",
            ));
        }
        let lazy = "lazy_itable_init=1,lazy_journal_init=1,nodiscard";
        run("mkfs.ext4", &["-q", "-F", "-m0", "-E", lazy, DATA_DISK])?;
    }
    // `discard` punches freed blocks out of the sparse host file. When the kernel finds damage, it
    // notes that in the superblock and stops the VM, so that the next start repairs it before
    // anything more is written.
    let opts = "discard,commit=15,errors=panic";
    let mount = || mount(DATA_DISK, "/var/lib", "ext4", libc::MS_NOATIME, opts);
    let damaged = is_ext4 && head[1082] & 2 != 0;
    if !damaged && mount().is_ok() {
        return Ok(());
    }
    log("the data disk is damaged, repairing it");
    let status = Command::new("e2fsck")
        .args(["-f", "-y", DATA_DISK])
        .status()?;
    match status.code() {
        Some(0..=3) => mount(), // 1 and 2: found and repaired
        _ => Err(io::Error::other(format!("e2fsck: {status}"))),
    }
}

fn run(cmd: &str, args: &[&str]) -> io::Result<()> {
    match Command::new(cmd).args(args).status() {
        Ok(s) if s.success() => Ok(()),
        Ok(s) => Err(io::Error::other(format!("{cmd}: {s}"))),
        Err(e) => Err(io::Error::other(format!("{cmd}: {e}"))),
    }
}

fn soft(what: &str, r: io::Result<()>) {
    if let Err(e) = r {
        eprintln!("coble-agent: {what}: {e}");
    }
}

fn mount(src: &str, dst: &str, ty: &str, flags: libc::c_ulong, data: &str) -> io::Result<()> {
    if dst != "/" {
        fs::create_dir_all(dst)?;
    }
    let c = |s: &str| CString::new(s).map_err(io::Error::other);
    let (s, d, t, o) = (c(src)?, c(dst)?, c(ty)?, c(data)?);
    // SAFETY: four NUL-terminated strings that outlive the call.
    let r = unsafe { libc::mount(s.as_ptr(), d.as_ptr(), t.as_ptr(), flags, o.as_ptr().cast()) };
    if r == 0 {
        return Ok(());
    }
    let e = io::Error::last_os_error();
    Err(io::Error::new(
        e.kind(),
        format!("mount {src} on {dst}: {e}"),
    ))
}

// ---------------------------------------------------------------------------------------------
// Engine

fn engine(settings: &[u8]) -> io::Result<()> {
    const SETTINGS: &str = "/run/daemon.json";
    let containerd = Command::new("containerd")
        .args(["--log-level", "warn"])
        .env("TMPDIR", "/run") // /tmp is the Mac's
        .spawn()?;
    CONTAINERD.store(containerd.id() as i32, Relaxed);
    soft("the kubelet's socket", kubelet::start());
    let gateway = names::mac().to_string();
    let mut args = vec!["-H", "unix:///run/docker.sock"];
    args.extend(["--containerd", CONTAINERD_SOCK, "--log-level", "warn"]);
    args.extend(["--firewall-backend", "nftables"]);
    args.extend(["--host-gateway-ip", &gateway]);
    // The host connects straight to container addresses, so no docker-proxy per port.
    args.push("--userland-proxy=false");
    args.extend(["--exec-opt", "native.cgroupdriver=cgroupfs"]);
    if !settings.is_empty() {
        fs::write(SETTINGS, settings)?;
        let file = ["--config-file", SETTINGS];
        let mut check = Command::new("dockerd");
        // A mistake must not keep all containers from starting.
        match check.args(&args).args(file).arg("--validate").output()? {
            fine if fine.status.success() => args.extend(file),
            wrong => eprintln!(
                "coble-agent: daemon.json is ignored: {}",
                String::from_utf8_lossy(&wrong.stderr).trim()
            ),
        }
    }
    // dockerd backs off for a full second when its first dial fails, so wait for the socket.
    wait_for(CONTAINERD_SOCK);
    log("containerd up");
    let dockerd = Command::new("dockerd")
        .args(args)
        .env("TMPDIR", "/run")
        .spawn()?;
    DOCKERD.store(dockerd.id() as i32, Relaxed);
    wait_for(DOCKER_SOCK);
    log("dockerd socket up");
    Ok(())
}

fn wait_for(path: &str) {
    let start = Instant::now();
    while !Path::new(path).exists() && start.elapsed() < Duration::from_secs(30) {
        thread::sleep(Duration::from_millis(1));
    }
}

/// Gives memory back to the Mac that the VM only uses to cache files: nearly all of it once the VM has
/// been idle for a minute. While it works, what nobody read lately, half a minute after the last file
/// came in. What returns right after that is in use, so it stays. That counts less and less, in case
/// that it was a mistake.
// ponytail: all at once. In steps guided by /proc/pressure/memory (off now, `psi=1` turns it on), if a
// workload has to read much again.
fn trim() {
    const KEEP: u64 = 48 << 10; // the engine's own programs, so that it answers quickly
    const WORTH_IT: u64 = 32 << 10;
    let (mut quiet, mut idle, mut cached, mut busy) = (0, 0, 0, 0);
    let (mut needed, mut trimmed) = ([0; 2], [false; 2]); // for each of the two steps
    loop {
        thread::sleep(Duration::from_secs(10));
        let kb = |key| numbers("/proc/meminfo", key).first().copied().unwrap_or(0);
        let now = kb("Cached:");
        quiet = if now > cached + 8192 { 0 } else { quiet + 1 };
        cached = now;
        // user nice system idle iowait irq softirq, in 1/100 s
        let cpu = numbers("/proc/stat", "cpu ");
        let ticks = cpu.iter().take(3).chain(cpu.iter().skip(5).take(2)).sum();
        let working = ticks > busy + 300; // a cluster at rest needs up to 200
        busy = ticks;
        if working {
            read_around(u32::MAX);
        }
        idle = if quiet == 0 || working { 0 } else { idle + 1 };
        needed = needed.map(|kb: u64| kb - kb / 512);
        let all = match (quiet, idle) {
            (_, 6..) => true,
            (3.., 0) => false,
            _ => continue,
        };
        let (needed, trimmed) = (&mut needed[all as usize], &mut trimmed[all as usize]);
        let (active, inactive) = (kb("Active(file):"), kb("Inactive(file):"));
        if std::mem::take(trimmed) {
            *needed = active + inactive;
        }
        let surplus = match all {
            true => (active + inactive).saturating_sub(KEEP),
            false => inactive,
        };
        if surplus > WORTH_IT && active + inactive > *needed + WORTH_IT {
            *trimmed = true;
            if all {
                read_around(4);
            }
            // Fails with EAGAIN if it frees less than asked for.
            let _ = fs::write(
                "/sys/fs/cgroup/memory.reclaim",
                format!("{surplus}K swappiness=0"),
            );
            // Only whole free blocks of 512 kB go back to the Mac.
            soft("compact", fs::write("/proc/sys/vm/compact_memory", "1"));
        }
    }
}

/// How many pages around the one that a program needs are read from its file. Many let it start fast.
/// Few, while all is idle, bring back only what is in use, a third of these files.
fn read_around(pages: u32) {
    static NOW: AtomicU32 = AtomicU32::new(u32::MAX);
    if NOW.swap(pages, Relaxed) != pages {
        soft(
            "mmap_around",
            fs::write(
                "/sys/module/filemap/parameters/mmap_around",
                pages.to_string(),
            ),
        );
    }
}

/// The numbers in the line of a /proc file that starts with `key`.
fn numbers(path: &str, key: &str) -> Vec<u64> {
    let text = fs::read_to_string(path).unwrap_or_default();
    let line = text.lines().find_map(|line| line.strip_prefix(key));
    let words = line.unwrap_or_default().split_whitespace();
    words.filter_map(|word| word.parse().ok()).collect()
}

fn reap() -> ! {
    loop {
        let mut status = 0;
        // SAFETY: plain syscall writing to a local.
        let pid = unsafe { libc::waitpid(-1, &mut status, 0) };
        let engine = pid > 0 && (pid == DOCKERD.load(Relaxed) || pid == CONTAINERD.load(Relaxed));
        if let Some(exited) = EXITS.lock().unwrap().remove(&pid) {
            let _ = exited.send(match libc::WIFEXITED(status) {
                true => libc::WEXITSTATUS(status),
                false => 128 + libc::WTERMSIG(status),
            });
        }
        if engine && !STOPPING.load(Relaxed) {
            eprintln!("coble-agent: engine process {pid} died (status {status:#x}), powering off");
            thread::spawn(|| poweroff());
        }
        if pid < 0 {
            thread::sleep(Duration::from_millis(50));
        }
    }
}

fn poweroff() -> ! {
    if !STOPPING.swap(true, Relaxed) {
        for pid in [DOCKERD.load(Relaxed), CONTAINERD.load(Relaxed)] {
            let start = Instant::now();
            // SAFETY: signalling our own children; pid 0 (never started) is skipped.
            while pid > 0 && start.elapsed() < Duration::from_secs(20) {
                if start.elapsed() < Duration::from_millis(2) {
                    unsafe { libc::kill(pid, libc::SIGTERM) };
                }
                if unsafe { libc::kill(pid, 0) } != 0 {
                    break;
                }
                thread::sleep(Duration::from_millis(2));
            }
        }
    }
    // SAFETY: no arguments to get wrong. Unmounting may fail if a container is stuck; the sync
    // before it and the ext4 journal keep the disk consistent either way.
    unsafe {
        libc::sync();
        libc::umount2(c"/var/lib".as_ptr(), 0);
        libc::reboot(libc::LINUX_REBOOT_CMD_POWER_OFF);
    }
    std::process::exit(1)
}

// ---------------------------------------------------------------------------------------------
// Host channels

fn docker(client: OwnedFd) {
    read_around(u32::MAX);
    doubt();
    wait_for(DOCKER_SOCK);
    match UnixStream::connect(DOCKER_SOCK) {
        Ok(engine) => pump(client, engine.into()),
        Err(e) => eprintln!("coble-agent: docker socket: {e}"),
    }
}

fn tcp(client: OwnedFd) {
    let target = line(&client).unwrap_or_default();
    if let Some(target) = target.strip_prefix("udp ") {
        if let Err(e) = udp(client, target) {
            eprintln!("coble-agent: forward to {target}, udp: {e}");
        }
        return;
    }
    match TcpStream::connect(&target) {
        Ok(s) => {
            let _ = s.set_nodelay(true);
            pump(client, s.into());
        }
        Err(e) => eprintln!("coble-agent: forward to {target}: {e}"),
    }
}

/// The packets of one client on the Mac, each with its length in front.
fn udp(client: OwnedFd, target: &str) -> io::Result<()> {
    let socket = UdpSocket::bind("0.0.0.0:0")?;
    socket.connect(target)?;
    let (answers, mut to_client) = (socket.try_clone()?, File::from(client.try_clone()?));
    let gone = Arc::new(AtomicBool::new(false));
    let answers = thread::spawn({
        let gone = gone.clone();
        move || {
            let mut packet = vec![0; 2 + 0xffff];
            while !gone.load(Relaxed) {
                match answers.recv(&mut packet[2..]) {
                    Ok(len) => {
                        packet[..2].copy_from_slice(&(len as u16).to_be_bytes());
                        if to_client.write_all(&packet[..2 + len]).is_err() {
                            break;
                        }
                    }
                    Err(_) => continue, // nobody listens there yet
                }
            }
        }
    });
    let mut from_client = BufReader::with_capacity(64 << 10, File::from(client));
    let (mut len, mut packet) = ([0; 2], vec![0; 0xffff]);
    while from_client.read_exact(&mut len).is_ok() {
        let packet = &mut packet[..u16::from_be_bytes(len).into()];
        if from_client.read_exact(packet).is_err() {
            break;
        }
        let _ = socket.send(packet);
    }
    gone.store(true, Relaxed);
    // SAFETY: a live socket. This is what wakes the other thread.
    unsafe { libc::shutdown(socket.as_raw_fd(), libc::SHUT_RDWR) };
    let _ = answers.join();
    Ok(())
}

fn ctl(client: OwnedFd) -> io::Result<()> {
    let request = line(&client)?;
    let mut words = request.split(' ');
    let mut num = |what: &str| -> io::Result<i64> {
        let word = words.next().and_then(|w| w.parse().ok());
        word.ok_or_else(|| io::Error::other(format!("bad {what} in {request:?}")))
    };
    let reply = match request.split(' ').next().unwrap_or_default() {
        "containers" => containers().to_string(),
        "poweroff" => poweroff(),
        "time" => {
            let _ = num("verb");
            let secs = Duration::from_secs(num("secs")?.clamp(0, 1 << 40) as u64);
            let now = secs + Duration::from_nanos(num("nanos")?.clamp(0, 999_999_999) as u64);
            let ours = SystemTime::now().duration_since(UNIX_EPOCH);
            // Databases mind a clock that jumps, so not for the time it took to get here.
            if ours.is_ok_and(|ours| ours.abs_diff(now) < Duration::from_millis(50)) {
                return File::from(client).write_all(b"0\n");
            }
            let ts = libc::timespec {
                tv_sec: now.as_secs() as i64,
                tv_nsec: now.subsec_nanos().into(),
            };
            // SAFETY: a valid timespec.
            unsafe { libc::clock_settime(libc::CLOCK_REALTIME, &ts) }.to_string()
        }
        "names" => names::set(&client).map(|()| "ok".to_string())?,
        "exec" => {
            let _ = num("verb");
            let (rows, cols, argc) = (num("rows")? as u16, num("cols")? as u16, num("argc")?);
            let argv = (0..argc.clamp(0, 1024))
                .map(|_| until(&client, 0))
                .collect::<io::Result<Vec<_>>>()?;
            return exec(client, rows, cols, &argv);
        }
        "changes" => return changes(client),
        "ls" => match list(&line(&client)?, &line(&client)?) {
            Ok(entries) => format!("ok\n{entries}"),
            Err(e) => format!("error: {e}"),
        },
        "cat" => {
            let (root, path) = (line(&client)?, line(&client)?);
            let mut out = File::from(client);
            return match open_in(&root, &path).and_then(regular_file) {
                Ok(mut f) => out
                    .write_all(b"ok\n")
                    .and_then(|()| io::copy(&mut f, &mut out).map(drop)),
                Err(e) => out.write_all(format!("error: {e}\n").as_bytes()),
            };
        }
        other => format!("unknown request {other:?}"),
    };
    File::from(client).write_all(format!("{reply}\n").as_bytes())
}

/// How often the kernel began to doubt what it knows about the Mac's files, and the Mac's end.
static DOUBTS: Mutex<(u64, Option<OwnedFd>)> = Mutex::new((0, None));

/// macOS reports changes about 10 ms late, and later if it is busy. A program that starts now shall
/// see all that happened before, so the kernel asks the Mac again for what it uses, until all of
/// that is reported.
fn doubt() {
    let mut doubts = DOUBTS.lock().unwrap();
    doubts.0 += 1;
    host_lag(true);
    if let (n, Some(mac)) = &*doubts {
        let n = format!("{n}\n");
        let flags = libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL;
        // SAFETY: a live socket, and as many bytes as there are. If this fails, the kernel goes on
        // asking until the next one gets through.
        unsafe { libc::send(mac.as_raw_fd(), n.as_ptr().cast(), n.len(), flags) };
    }
}

/// Of guest/kernel.patch.
fn host_lag(lag: bool) {
    let lag = if lag { "1" } else { "0" };
    soft(
        "host_lag",
        fs::write("/sys/module/fuse/parameters/host_lag", lag),
    );
}

/// Reads `<inotify mask> <path>\0` for each file that changed on the Mac. The kernel then drops
/// what it cached for the file and wakes inotify watchers. No path: anything may have changed.
/// A number instead: all that happened before this doubt is reported.
fn changes(client: OwnedFd) -> io::Result<()> {
    DOUBTS.lock().unwrap().1 = Some(client.try_clone()?);
    doubt(); // those before had nobody to tell
    let mut records = BufReader::new(File::from(client));
    let mut open: Option<(Vec<u8>, File)> = None;
    let mut record = Vec::new();
    while records.read_until(0, &mut record)? > 0 {
        record.pop();
        let mut fields = record.splitn(2, |b| *b == b' ');
        let mask = fields
            .next()
            .and_then(|m| str::from_utf8(m).ok()?.parse().ok());
        let (Some(mask), Some(path)) = (mask, fields.next()) else {
            return Err(io::Error::other("bad change record"));
        };
        if let Some(slash) = path.iter().rposition(|b| *b == b'/') {
            let parent = &path[..slash.max(1)];
            if open.as_ref().is_none_or(|(p, _)| p != parent) {
                let dir = File::open(OsStr::from_bytes(parent));
                open = dir.ok().map(|d| (parent.to_vec(), d));
            }
            if let Some((_, dir)) = &open {
                host_change(dir, mask, &path[slash + 1..]);
            }
        } else if !path.is_empty() {
            let doubts = DOUBTS.lock().unwrap();
            if path == doubts.0.to_string().as_bytes() {
                host_lag(false);
            }
        } else {
            for line in fs::read_to_string("/proc/mounts")?.lines() {
                let mut f = line.split(' ');
                if let (Some(dir), Some("virtiofs")) = (f.nth(1), f.next()) {
                    soft(dir, File::open(dir).map(|d| host_change(&d, 0, b"")));
                }
            }
        }
        if records.buffer().is_empty() {
            open = None;
        }
        record.clear();
    }
    Ok(())
}

/// FUSE_IOC_HOST_CHANGE from guest/virtiofs.patch.
fn host_change(dir: &File, mask: u32, name: &[u8]) {
    #[repr(C)]
    struct Change {
        mask: u32,
        name: [u8; 256],
    }
    const REQUEST: u32 = 1 << 30 | (size_of::<Change>() as u32) << 16 | 229 << 8 | 64;
    let mut change = Change {
        mask,
        name: [0; 256],
    };
    if name.len() < change.name.len() {
        change.name[..name.len()].copy_from_slice(name);
        // SAFETY: the kernel reads exactly this struct. A failure leaves the short-lived caches
        // to expire on their own.
        unsafe { libc::ioctl(dir.as_raw_fd(), REQUEST as _, &change) };
    }
}

/// Opens `path` as if `root` were "/", so no symlink inside a container can lead out of it.
fn open_in(root: &str, path: &str) -> io::Result<File> {
    let root = File::open(root)?;
    let path = CString::new(path).map_err(io::Error::other)?;
    // SAFETY: an all-zero open_how is valid, and the pointers outlive the call.
    unsafe {
        let mut how: libc::open_how = std::mem::zeroed();
        // NONBLOCK: opening a FIFO must not hang.
        how.flags = (libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NONBLOCK) as u64;
        how.resolve = libc::RESOLVE_IN_ROOT;
        let size = size_of::<libc::open_how>();
        let fd = libc::syscall(
            libc::SYS_openat2,
            root.as_raw_fd(),
            path.as_ptr(),
            &how,
            size,
        );
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(File::from_raw_fd(fd as i32))
    }
}

fn regular_file(f: File) -> io::Result<File> {
    if f.metadata()?.is_file() {
        return Ok(f);
    }
    Err(io::Error::other("not a regular file"))
}

/// One line per entry: `<d|f|l|o> <octal mode> <size> <mtime> <name>`.
fn list(root: &str, path: &str) -> io::Result<String> {
    let dir = open_in(root, path)?;
    let mut out = String::new();
    for entry in fs::read_dir(format!("/proc/self/fd/{}", dir.as_raw_fd()))? {
        let entry = entry?;
        let Ok(m) = entry.metadata() else { continue }; // deleted meanwhile
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.contains('\n') {
            continue; // ponytail: not representable in a line protocol, and no sane file has one
        }
        let kind = match m.file_type() {
            t if t.is_dir() => 'd',
            t if t.is_file() => 'f',
            t if t.is_symlink() => 'l',
            _ => 'o',
        };
        let line = (kind, m.mode() & 0o7777, m.len(), m.mtime());
        out += &format!("{} {:o} {} {} {name}\n", line.0, line.1, line.2, line.3);
    }
    Ok(out)
}

/// Running containers, counted by their shims so custom cgroup parents are included.
fn containers() -> usize {
    let Ok(procs) = fs::read_dir("/proc") else {
        return 0;
    };
    procs
        .flatten()
        .filter(|p| p.file_name().as_encoded_bytes()[0].is_ascii_digit())
        .filter(|p| {
            fs::read(p.path().join("comm")).is_ok_and(|c| c.starts_with(b"containerd-shim"))
        })
        .count()
}

/// Runs a command for `coble shell`, see `PORT_CTL`.
// ponytail: the terminal keeps the size it started with. Another request could pass on a new one.
fn exec(client: OwnedFd, rows: u16, cols: u16, argv: &[String]) -> io::Result<()> {
    doubt();
    let mut cmd = Command::new("/bin/sh"); // which says so if it cannot run the program
    cmd.args(["-c", "exec \"$@\"", "sh"])
        .args(argv)
        .env("TERM", "xterm-256color")
        .env("HOME", "/root")
        .current_dir("/");
    let mut terminal = None;
    let mut output = if rows > 0 {
        let (master, slave) = pty(rows, cols)?;
        cmd.stdin(slave.try_clone()?)
            .stdout(slave.try_clone()?)
            .stderr(slave);
        // SAFETY: only async-signal-safe calls between fork and exec.
        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                libc::ioctl(0, libc::TIOCSCTTY, 0);
                Ok(())
            });
        }
        terminal = Some(master.try_clone()?);
        File::from(master)
    } else {
        let (output, theirs) = io::pipe()?;
        cmd.stdin(client.try_clone()?)
            .stdout(theirs.try_clone()?)
            .stderr(theirs);
        File::from(OwnedFd::from(output))
    };
    let (exited, status) = channel();
    let pid = {
        let mut exits = EXITS.lock().unwrap(); // so that it cannot exit before it is in there
        let pid = cmd.spawn()?.id() as i32;
        exits.insert(pid, exited);
        pid
    };
    drop(cmd); // and our copies of its side with it, so that we see when it is done
    if let Some(terminal) = terminal {
        let input = client.try_clone()?;
        thread::spawn(move || {
            one_way(&input, &terminal);
            if EXITS.lock().unwrap().contains_key(&pid) {
                // SAFETY: a signal to a process group of our own.
                unsafe { libc::kill(-pid, libc::SIGHUP) }; // the window was closed
            }
        });
    }

    let mut client = File::from(client);
    let (mut buf, mut out) = (vec![0; 64 << 10], Vec::new());
    loop {
        match output.read(&mut buf) {
            Ok(n @ 1..) => {
                out.clear();
                for part in buf[..n].split_inclusive(|b| *b == 0) {
                    out.extend(part);
                    out.extend(part.last().filter(|b| **b == 0));
                }
                client.write_all(&out)?;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            _ => break, // a terminal ends with an error
        }
    }
    client.write_all(&[0, 1, status.recv().unwrap_or(1) as u8])
}

fn pty(rows: u16, cols: u16) -> io::Result<(OwnedFd, OwnedFd)> {
    let size = libc::winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    let (mut master, mut slave) = (0, 0);
    let (name, termios) = (std::ptr::null_mut(), std::ptr::null());
    // SAFETY: out-pointers to locals; the name and the settings are optional. On success, both
    // descriptors are new and nobody else's.
    unsafe {
        match libc::openpty(&mut master, &mut slave, name, termios, &size) {
            0 => Ok((OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave))),
            _ => Err(io::Error::last_os_error()),
        }
    }
}

fn line(fd: &OwnedFd) -> io::Result<String> {
    until(fd, b'\n')
}

fn until(fd: &OwnedFd, end: u8) -> io::Result<String> {
    let mut f = File::from(fd.try_clone()?);
    let (mut out, mut b) = (Vec::new(), [0u8]);
    while f.read(&mut b)? == 1 && b[0] != end {
        out.push(b[0]);
        if out.len() > 128 << 10 {
            return Err(io::Error::other("request too long"));
        }
    }
    String::from_utf8(out).map_err(io::Error::other)
}

/// Copies both ways until both directions end, passing half-closes through.
fn pump(a: OwnedFd, b: OwnedFd) {
    let (a, b) = (Arc::new(a), Arc::new(b));
    let (a2, b2) = (a.clone(), b.clone());
    let t = thread::Builder::new()
        .stack_size(64 << 10)
        .spawn(move || one_way(&a2, &b2));
    one_way(&b, &a);
    if let Ok(t) = t {
        let _ = t.join();
    }
}

/// Moves the data through a pipe, which holds on to the sender's pages instead of copying them.
fn one_way(from: &OwnedFd, to: &OwnedFd) {
    const LITTLE: usize = 16 << 10;
    const ROOM: usize = 1 << 20;
    let mut pipe = [-1; 2];
    // SAFETY: the pipe is closed below, and the caller's Arcs keep the other descriptors open.
    unsafe {
        libc::pipe2(pipe.as_mut_ptr(), libc::O_CLOEXEC);
        libc::fcntl(pipe[1], libc::F_SETPIPE_SZ, ROOM);
        let (from, to) = (from.as_raw_fd(), to.as_raw_fd());
        let splice = |from, to, len| loop {
            let n = libc::splice(from, ptr::null_mut(), to, ptr::null_mut(), len, 0);
            if n >= 0 || *libc::__errno_location() != libc::EINTR {
                return n.max(0) as usize;
            }
        };
        // Waiting inside of the read would also end each time that the other direction has sent
        // something.
        let mut input = libc::pollfd {
            fd: from,
            events: libc::POLLIN,
            revents: 0,
        };
        // The kernel gets pages for all that is asked for, so a short message asks for little.
        let mut ask = LITTLE;
        'copy: loop {
            libc::poll(&mut input, 1, -1);
            let mut left = splice(from, pipe[1], ask);
            ask = if left < LITTLE { LITTLE } else { ROOM };
            if left == 0 {
                break;
            }
            while left > 0 {
                let sent = splice(pipe[0], to, left);
                if sent == 0 {
                    libc::shutdown(from, libc::SHUT_RD); // the reader is gone: unblock the writer
                    break 'copy;
                }
                left -= sent;
            }
        }
        libc::shutdown(to, libc::SHUT_WR);
        libc::close(pipe[0]);
        libc::close(pipe[1]);
    }
}

// ---------------------------------------------------------------------------------------------
// vsock

fn serve(port: u32, handle: fn(OwnedFd)) {
    let listener = vsock(port, libc::VMADDR_CID_ANY, |fd, addr, len| unsafe {
        // SAFETY: called with a live socket and a matching sockaddr_vm.
        if libc::bind(fd, addr, len) != 0 {
            -1
        } else {
            libc::listen(fd, 1024)
        }
    });
    let listener = match listener {
        Ok(l) => l,
        Err(e) => return eprintln!("coble-agent: vsock {port}: {e}"),
    };
    thread::spawn(move || {
        loop {
            // SAFETY: accept on a listening socket; a non-negative result is a new descriptor.
            let fd = unsafe {
                libc::accept4(
                    listener.as_raw_fd(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    libc::SOCK_CLOEXEC,
                )
            };
            if fd < 0 {
                thread::sleep(Duration::from_millis(10));
                continue;
            }
            let conn = unsafe { OwnedFd::from_raw_fd(fd) };
            let _ = thread::Builder::new()
                .stack_size(128 << 10)
                .spawn(move || handle(conn));
        }
    });
}

fn vsock_connect(port: u32) -> io::Result<OwnedFd> {
    // SAFETY: called with a live socket and a matching sockaddr_vm.
    vsock(port, libc::VMADDR_CID_HOST, |fd, addr, len| unsafe {
        libc::connect(fd, addr, len)
    })
}

fn vsock(
    port: u32,
    cid: u32,
    open: impl Fn(i32, *const libc::sockaddr, libc::socklen_t) -> i32,
) -> io::Result<OwnedFd> {
    // SAFETY: sockaddr_vm is plain data, and the descriptor is owned as soon as it is checked.
    unsafe {
        let fd = libc::socket(libc::AF_VSOCK, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0);
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let fd = OwnedFd::from_raw_fd(fd);
        // How much may be on its way, in either direction. 256 KB, the default, is four packets.
        // ponytail: every client that reads slowly can hold this much memory. Make it grow with use,
        // as TCP does, if somebody has hundreds of them.
        // SO_VM_SOCKETS_BUFFER_MAX_SIZE (2) limits SO_VM_SOCKETS_BUFFER_SIZE (0).
        for option in [2, 0] {
            let size: u64 = 4 << 20;
            let (at, len) = ((&raw const size).cast(), size_of::<u64>() as _);
            libc::setsockopt(fd.as_raw_fd(), libc::AF_VSOCK, option, at, len);
        }
        let mut addr: libc::sockaddr_vm = std::mem::zeroed();
        addr.svm_family = libc::AF_VSOCK as _;
        addr.svm_port = port;
        addr.svm_cid = cid;
        let len = size_of::<libc::sockaddr_vm>() as libc::socklen_t;
        match open(fd.as_raw_fd(), (&raw const addr).cast(), len) {
            0 => Ok(fd),
            _ => Err(io::Error::last_os_error()),
        }
    }
}
