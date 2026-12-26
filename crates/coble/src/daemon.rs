//! The one background process: it is the VM, the Docker socket and the port forwarder.
//!
//! launchd owns the listening socket. The first client starts this process, and when nothing has
//! used the VM for a while the guest powers off, which ends the process. Asleep costs nothing.

use crate::{
    config::{Config, sysctl},
    names::Names,
    vm::{
        self,
        proto::{PORT_DOCKER, PORT_TCP},
    },
    watch,
};
use anyhow::{Context, Result, bail};
use krun_devices::virtio::vsock::connect_to_guest;
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::{HashMap, hash_map::Entry},
    fs, io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::net::UnixListener as StdListener,
    },
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    },
    time::{Duration, Instant, SystemTime},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, copy_bidirectional_with_sizes},
    net::{TcpListener, TcpStream, UdpSocket, UnixListener, UnixStream},
    signal::unix::{SignalKind, signal},
    sync::{mpsc, watch as flag},
    task::JoinHandle,
};

const COPY_BUF: usize = 256 << 10;

pub fn run() -> Result<()> {
    let started = Instant::now();
    raise_file_limit();
    let cfg = Arc::new(Config::load()?);
    let clients = docker_socket(&cfg)?;
    let _locked = vm::data_disk(&cfg)?; // before anything that a running engine would notice
    let from_guest = |name| {
        let path = cfg.path(name);
        let _ = fs::remove_file(&path);
        StdListener::bind(&path).with_context(|| format!("binding {}", path.display()))
    };
    let (up, host) = (from_guest("up.sock")?, from_guest("host.sock")?);

    let vmm = vm::build(&cfg)?;
    log::info!("VM built in {:?}", started.elapsed());

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    rt.spawn(async move {
        if let Err(e) = serve(cfg, clients, up, host, started).await {
            log::error!("{e:#}");
            std::process::exit(1);
        }
    });
    // Runs the device loop on this thread; the process exits when the guest powers off.
    match vmm.run_and_exit() {
        Ok(never) => match never {},
        Err(e) => bail!("starting the VM: {e}"),
    }
}

/// Every file open in a container is open here, too, and launchd starts us with a limit of 256.
fn raise_file_limit() {
    let most = sysctl::<i32>(c"kern.maxfilesperproc") as u64;
    // SAFETY: `limit` is a plain struct that both calls only use while they run.
    unsafe {
        let mut limit = std::mem::zeroed();
        libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit);
        limit.rlim_cur = limit.rlim_max.min(most);
        if libc::setrlimit(libc::RLIMIT_NOFILE, &limit) != 0 {
            log::warn!("open files are limited: {}", io::Error::last_os_error());
        }
    }
}

/// The socket launchd is holding for us, or our own when run by hand.
fn docker_socket(cfg: &Config) -> Result<StdListener> {
    unsafe extern "C" {
        fn launch_activate_socket(name: *const i8, fds: *mut *mut i32, count: *mut usize) -> i32;
    }
    let (mut fds, mut count) = (std::ptr::null_mut(), 0);
    // SAFETY: on success launchd hands over a malloc'd array of `count` descriptors that we own.
    let listener = unsafe {
        let r = launch_activate_socket(c"docker".as_ptr(), &mut fds, &mut count);
        let listener = (r == 0 && count > 0).then(|| StdListener::from_raw_fd(*fds));
        libc::free(fds.cast());
        listener
    };
    if let Some(l) = listener {
        // launchd also runs its jobs once at login: no VM before somebody asks for it.
        let mut client = libc::pollfd {
            fd: l.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: one valid pollfd, for the length of the call.
        if unsafe { libc::poll(&mut client, 1, 10_000) } == 0 {
            std::process::exit(0);
        }
        return Ok(l);
    }
    let path = cfg.path("docker.sock");
    if std::os::unix::net::UnixStream::connect(&path).is_ok() {
        bail!("coble is already serving {}", path.display());
    }
    let _ = fs::remove_file(&path);
    StdListener::bind(&path).with_context(|| format!("binding {}", path.display()))
}

async fn serve(
    cfg: Arc<Config>,
    clients: StdListener,
    up: StdListener,
    host: StdListener,
    t0: Instant,
) -> Result<()> {
    let (ready_tx, ready) = flag::channel(false);
    up.set_nonblocking(true)?;
    let up = UnixListener::from_std(up)?;
    let settings = cfg.path("daemon.json");
    tokio::spawn(async move {
        if let Ok((mut guest, _)) = up.accept().await {
            // The guest waits for the end of this, so it is there before Docker starts.
            if let Ok(settings) = fs::read(settings) {
                let _ = guest.write_all(&settings).await;
            }
            drop(guest);
            log::info!("guest up {:?} after launch", t0.elapsed());
            let _ = ready_tx.send(true);
            std::future::pending::<()>().await; // dropping the sender would look like a failure
        }
    });

    host.set_nonblocking(true)?;
    tokio::spawn(localhost(UnixListener::from_std(host)?));

    let active = Arc::new(AtomicUsize::new(0));
    let (closing_tx, closing) = flag::channel(false);
    clients.set_nonblocking(true)?;
    let clients = UnixListener::from_std(clients)?;
    tokio::spawn(accept(clients, ready.clone(), closing, active.clone()));
    tokio::spawn(containers(cfg.clone(), ready.clone()));

    // The Mac shuts down, or somebody ends this process. Databases get to finish what they write.
    let (mut term, mut int) = (
        signal(SignalKind::terminate())?,
        signal(SignalKind::interrupt())?,
    );
    let mut told_to_stop = async || tokio::select! { _ = term.recv() => {}, _ = int.recv() => {} };
    tokio::select! {
        _ = wait(ready) => {}
        _ = told_to_stop() => std::process::exit(0), // nothing runs in there yet
    }
    let why = tokio::select! {
        _ = idle(&cfg, &active) => "idle",
        _ = told_to_stop() => "told to stop",
    };
    // Stop accepting first: anything that connects from here on waits in launchd's backlog and
    // starts a fresh VM.
    let _ = closing_tx.send(true);
    log::info!("{why}, powering off");
    ctl(&cfg, "poweroff").await?;
    std::future::pending().await
}

async fn wait(mut set: flag::Receiver<bool>) {
    let _ = set.wait_for(|set| *set).await;
}

/// Counts a client for as long as it lives.
struct Active(Arc<AtomicUsize>);

impl Drop for Active {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Relaxed);
    }
}

async fn accept(
    clients: UnixListener,
    ready: flag::Receiver<bool>,
    closing: flag::Receiver<bool>,
    active: Arc<AtomicUsize>,
) {
    loop {
        let client = tokio::select! {
            c = clients.accept() => match c {
                Ok((c, _)) => c,
                Err(e) => { log::warn!("accept: {e}"); tokio::time::sleep(Duration::from_millis(50)).await; continue }
            },
            _ = wait(closing.clone()) => return,
        };
        let ready = ready.clone();
        active.fetch_add(1, Relaxed);
        let active = Active(active.clone());
        tokio::spawn(async move {
            wait(ready).await;
            if let Ok(client) = client.into_std() {
                connect_to_guest(PORT_DOCKER, vec![], client.into(), Box::new(active));
            }
        });
    }
}

/// Returns once there has been no client and no container for `idle_secs`, and keeps the guest's
/// clock right until then: it stops while the Mac sleeps.
async fn idle(cfg: &Config, active: &AtomicUsize) {
    let limit = match cfg.idle_secs {
        0 => Duration::MAX,
        secs => Duration::from_secs(secs),
    };
    let tick = (limit / 4).clamp(Duration::from_secs(1), Duration::from_secs(15));
    let mut since = Instant::now();
    while since.elapsed() < limit {
        if let Ok(now) = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH) {
            let now = format!("time {} {}", now.as_secs(), now.subsec_nanos());
            let _ = ctl(cfg, &now).await;
        }
        tokio::time::sleep(tick).await;
        if active.load(Relaxed) > 0 || ctl(cfg, "containers").await.as_deref().unwrap_or("?") != "0"
        {
            since = Instant::now();
        }
    }
}

/// Containers reach the Mac's localhost as `host.docker.internal`.
async fn localhost(guests: UnixListener) {
    loop {
        let Ok((mut guest, _)) = guests.accept().await else {
            tokio::time::sleep(Duration::from_millis(50)).await;
            continue;
        };
        tokio::spawn(async move {
            let mut port = 0u32;
            loop {
                match guest.read_u8().await? {
                    b'\n' => break,
                    digit => port = port * 10 + u32::from(digit.wrapping_sub(b'0').min(9)),
                }
                if port > 0xffff {
                    return Ok((0, 0));
                }
            }
            let port = port as u16;
            let mut server = match TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await {
                Ok(server) => server,
                Err(_) => TcpStream::connect((Ipv6Addr::LOCALHOST, port)).await?,
            };
            let _ = server.set_nodelay(true);
            guest.write_u8(b'+').await?;
            copy_bidirectional_with_sizes(&mut guest, &mut server, COPY_BUF, COPY_BUF).await
        });
    }
}

/// One request to the guest agent.
pub async fn ctl(cfg: &Config, request: &str) -> Result<String> {
    let mut s = UnixStream::connect(cfg.path("ctl.sock")).await?;
    s.write_all(format!("{request}\n").as_bytes()).await?;
    let mut reply = String::new();
    s.read_to_string(&mut reply).await?;
    Ok(reply.trim().to_string())
}

// ---------------------------------------------------------------------------------------------
// Published ports and mounted folders

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Container {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    names: Vec<String>,
    labels: Option<HashMap<String, String>>,
    #[serde(default)]
    ports: Vec<Port>,
    #[serde(default)]
    mounts: Vec<Mount>,
    network_settings: Networks,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Mount {
    #[serde(rename = "Type")]
    kind: String,
    #[serde(default)]
    source: PathBuf,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Port {
    private_port: u16,
    public_port: Option<u16>,
    #[serde(rename = "Type")]
    protocol: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Networks {
    networks: HashMap<String, Endpoint>,
}

#[derive(Deserialize)]
struct Endpoint {
    #[serde(rename = "IPAddress", default)]
    ip: String,
}

impl Container {
    /// None if it shares a network with the VM or another container.
    pub fn ip(&self) -> Option<&str> {
        let mut networks = self.network_settings.networks.values();
        networks.find_map(|e| Some(&*e.ip).filter(|ip| !ip.is_empty()))
    }

    /// The published ones and those that its image declares.
    pub fn tcp_ports(&self) -> impl Iterator<Item = u16> {
        let tcp = self.ports.iter().filter(|p| p.protocol == "tcp");
        tcp.map(|p| p.private_port)
    }

    fn in_swarm(&self) -> bool {
        let labels = self.labels.as_ref();
        labels.is_some_and(|l| l.contains_key("com.docker.swarm.service.id"))
    }

    pub fn dns_names(&self) -> Vec<String> {
        let label = |key| self.labels.as_ref()?.get(key);
        let service = label("com.docker.compose.service");
        let service = service.zip(label("com.docker.compose.project"));
        let names = self
            .names
            .iter()
            .map(|n| n.trim_start_matches('/').to_string());
        let names = names.chain(service.map(|(service, project)| format!("{service}.{project}")));
        let valid = |c: char| c.is_ascii_alphanumeric() || "-_".contains(c);
        let names = names.filter(|name| {
            let mut labels = name.split('.');
            labels.all(|l| (1..64).contains(&l.len()) && l.chars().all(valid))
        });
        names.map(|name| name.to_ascii_lowercase()).collect()
    }
}

/// Mac port -> container address, straight to the container so NAT rules are never involved.
fn published(containers: &[Container]) -> HashMap<(Protocol, u16), String> {
    let mut out = HashMap::new();
    for c in containers {
        let Some(ip) = c.ip() else {
            continue;
        };
        for p in &c.ports {
            if let (Some(protocol), Some(public)) = (Protocol::named(&p.protocol), p.public_port) {
                out.insert((protocol, public), format!("{ip}:{}", p.private_port));
            }
        }
    }
    out
}

/// A swarm spreads each of its ports over a service's containers, so these lead to the VM itself.
fn swarm_ports(services: &Value) -> Vec<((Protocol, u16), String)> {
    let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let services = list(services).into_iter();
    let ports = services.flat_map(|s| list(&s["Endpoint"]["Ports"]));
    let ports = ports.filter(|p| p["PublishMode"] == "ingress");
    ports
        .filter_map(|p| {
            let public = p["PublishedPort"].as_u64()?.try_into().ok()?;
            let protocol = Protocol::named(p["Protocol"].as_str()?)?;
            Some(((protocol, public), format!("127.0.0.1:{public}")))
        })
        .collect()
}

async fn containers(cfg: Arc<Config>, ready: flag::Receiver<bool>) {
    wait(ready).await;
    watch::start(cfg.clone());
    let mut open = HashMap::new();
    let mut watcher = watch::Watcher::default();
    let mut names = Names::default();
    loop {
        if let Err(e) = follow_containers(&cfg, &mut open, &mut watcher, &mut names).await {
            log::warn!("watching containers: {e:#}");
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Protocol {
    Tcp,
    Udp,
}

impl Protocol {
    fn named(name: &str) -> Option<Self> {
        match name {
            "tcp" => Some(Self::Tcp),
            "udp" => Some(Self::Udp),
            _ => None,
        }
    }
}

type Open = HashMap<(Protocol, u16), (String, JoinHandle<()>)>;

async fn follow_containers(
    cfg: &Config,
    open: &mut Open,
    watcher: &mut watch::Watcher,
    names: &mut Names,
) -> Result<()> {
    let engine = cfg.path("vm.sock");
    // {"type":["container"],"event":["start","die"]}
    let filter =
        "%7B%22type%22%3A%5B%22container%22%5D%2C%22event%22%3A%5B%22start%22%2C%22die%22%5D%7D";
    let mut events = get(&engine, &format!("/events?filters={filter}"))
        .await?
        .lines();
    loop {
        // Subscribed before listing, so a container that starts in between is not missed.
        let mut body = String::new();
        get(&engine, "/containers/json")
            .await?
            .read_to_string(&mut body)
            .await?;
        let running: Vec<Container> = serde_json::from_str(&body)?;
        let mounts = running.iter().flat_map(|c| &c.mounts);
        let binds = mounts.filter(|m| m.kind == "bind").map(|m| &m.source);
        watcher.set(binds, &cfg.shares);
        let mut want = published(&running);
        if running.iter().any(Container::in_swarm) {
            let mut services = String::new();
            let mut reply = get(&engine, "/services").await?;
            reply.read_to_string(&mut services).await?;
            want.extend(swarm_ports(&serde_json::from_str(&services)?));
        }
        open.retain(|port, (target, task)| {
            let keep = want.get(port) == Some(target);
            if !keep {
                task.abort();
            }
            keep
        });
        for ((protocol, port), target) in want {
            if let Entry::Vacant(free) = open.entry((protocol, port)) {
                let forwarded = match protocol {
                    Protocol::Tcp => forward(cfg, port, &target).await,
                    Protocol::Udp => forward_udp(cfg, port, &target).await,
                };
                match forwarded {
                    Ok(task) => _ = free.insert((target, task)),
                    Err(e) => log::warn!("{protocol:?} port {port} is not forwarded: {e}"),
                }
            }
        }
        if let Err(e) = names.update(cfg, &running).await {
            log::warn!("container names: {e:#}");
        }
        if events.next_line().await?.is_none() {
            bail!("the event stream ended");
        }
    }
}

/// Where published ports listen on the Mac.
fn listen_on(cfg: &Config) -> (IpAddr, IpAddr) {
    match cfg.lan {
        true => (Ipv4Addr::UNSPECIFIED.into(), Ipv6Addr::UNSPECIFIED.into()),
        false => (Ipv4Addr::LOCALHOST.into(), Ipv6Addr::LOCALHOST.into()),
    }
}

async fn forward(cfg: &Config, port: u16, target: &str) -> io::Result<JoinHandle<()>> {
    let target = format!("{target}\n").into_bytes();
    let (v4, v6) = listen_on(cfg);
    let v4 = TcpListener::bind((v4, port)).await?;
    // `localhost` resolves to ::1 first in many clients. Losing it only costs them a retry.
    let v6 = TcpListener::bind((v6, port)).await.ok();
    Ok(tokio::spawn(async move {
        loop {
            let conn = match &v6 {
                Some(v6) => tokio::select! { c = v4.accept() => c, c = v6.accept() => c },
                None => v4.accept().await,
            };
            let Ok((client, _)) = conn else {
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            };
            let _ = client.set_nodelay(true);
            if let Ok(client) = client.into_std() {
                connect_to_guest(PORT_TCP, target.clone(), client.into(), Box::new(()));
            }
        }
    }))
}

/// UDP has no connections, so each client's address gets one to the guest, until it is quiet.
async fn forward_udp(cfg: &Config, port: u16, target: &str) -> io::Result<JoinHandle<()>> {
    let target = format!("udp {target}\n").into_bytes();
    let (v4, v6) = listen_on(cfg);
    let v4 = Arc::new(udp_socket(v4, port).await?);
    let v6 = udp_socket(v6, port).await.ok().map(Arc::new);
    Ok(tokio::spawn(async move {
        let clients = |socket: Arc<UdpSocket>| {
            let target = target.clone();
            async move {
                let mut clients: HashMap<SocketAddr, mpsc::Sender<Vec<u8>>> = HashMap::new();
                let mut packet = vec![0; 64 << 10];
                loop {
                    // An error is about a client that has gone: its last answer found nobody.
                    let Ok((len, from)) = socket.recv_from(&mut packet).await else {
                        continue;
                    };
                    let client = match clients.get(&from).filter(|c| !c.is_closed()) {
                        Some(client) => client,
                        None => {
                            clients.retain(|_, c| !c.is_closed());
                            let (send, packets) = mpsc::channel(256);
                            let socket = socket.clone();
                            tokio::spawn(udp_client(socket, from, target.clone(), packets));
                            clients.entry(from).insert_entry(send).into_mut()
                        }
                    };
                    let _ = client.try_send(packet[..len].to_vec()); // or it is lost, as UDP may be
                }
            }
        };
        match v6 {
            Some(v6) => _ = tokio::join!(clients(v4), clients(v6)),
            None => clients(v4).await,
        }
    }))
}

async fn udp_socket(ip: IpAddr, port: u16) -> io::Result<UdpSocket> {
    let socket = UdpSocket::bind((ip, port)).await?;
    let room: i32 = 1 << 20;
    // SAFETY: a live socket and options that are one int. macOS only sends up to 9 KB by default.
    unsafe {
        for option in [libc::SO_SNDBUF, libc::SO_RCVBUF] {
            let (at, len) = ((&raw const room).cast(), size_of::<i32>() as _);
            libc::setsockopt(socket.as_raw_fd(), libc::SOL_SOCKET, option, at, len);
        }
    }
    Ok(socket)
}

/// Every packet goes over the connection with its length in front, two bytes, in both directions.
async fn udp_client(
    socket: Arc<UdpSocket>,
    client: SocketAddr,
    target: Vec<u8>,
    mut packets: mpsc::Receiver<Vec<u8>>,
) -> io::Result<()> {
    const QUIET: Duration = Duration::from_secs(90);
    let (ours, guests) = std::os::unix::net::UnixStream::pair()?;
    connect_to_guest(PORT_TCP, target, guests.into(), Box::new(()));
    ours.set_nonblocking(true)?;
    let (from_guest, mut to_guest) = UnixStream::from_std(ours)?.into_split();
    let answered = Arc::new(AtomicBool::new(false));
    let answers = tokio::spawn({
        let answered = answered.clone();
        async move {
            let (mut from_guest, mut packet) = (BufReader::new(from_guest), vec![0; 64 << 10]);
            while let Ok(len) = from_guest.read_u16().await {
                let packet = &mut packet[..len.into()];
                if from_guest.read_exact(packet).await.is_err() {
                    break;
                }
                answered.store(true, Relaxed);
                let _ = socket.send_to(packet, client).await;
            }
        }
    });
    loop {
        match tokio::time::timeout(QUIET, packets.recv()).await {
            Ok(Some(mut packet)) => {
                let len = (packet.len() as u16).to_be_bytes();
                packet.splice(..0, len);
                if to_guest.write_all(&packet).await.is_err() {
                    break;
                }
            }
            Err(_) if answered.swap(false, Relaxed) => {} // it only listens
            _ => break,
        }
    }
    answers.abort();
    Ok(())
}

/// GET over HTTP/1.0: the engine then streams the bare body and closes, so no HTTP library is
/// needed even for the endless event stream.
async fn get(socket: &Path, path: &str) -> Result<BufReader<UnixStream>> {
    let mut s = UnixStream::connect(socket).await?;
    s.write_all(format!("GET {path} HTTP/1.0\r\nHost: coble\r\n\r\n").as_bytes())
        .await?;
    let mut r = BufReader::new(s);
    let mut line = String::new();
    r.read_line(&mut line).await?;
    if line.split(' ').nth(1) != Some("200") {
        bail!("GET {path}: {}", line.trim());
    }
    while line.trim() != "" {
        line.clear();
        r.read_line(&mut line).await?;
    }
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn published_ports_point_at_the_container() {
        let json = r#"[
          {"Ports":[{"IP":"0.0.0.0","PrivatePort":80,"PublicPort":8080,"Type":"tcp"},
                    {"IP":"::","PrivatePort":80,"PublicPort":8080,"Type":"tcp"},
                    {"PrivatePort":443,"Type":"tcp"},
                    {"IP":"0.0.0.0","PrivatePort":53,"PublicPort":5353,"Type":"udp"}],
           "NetworkSettings":{"Networks":{"bridge":{"IPAddress":"172.17.0.2"}}}},
          {"Ports":[],"NetworkSettings":{"Networks":{"host":{"IPAddress":""}}}}]"#;
        let got = published(&serde_json::from_str::<Vec<Container>>(json).unwrap());
        let want = [
            ((Protocol::Tcp, 8080), "172.17.0.2:80".to_string()),
            ((Protocol::Udp, 5353), "172.17.0.2:53".to_string()),
        ];
        assert_eq!(got, HashMap::from(want));
    }

    #[test]
    fn a_swarms_ports_point_at_the_vm() {
        let json = r#"[
          {"Endpoint":{"Ports":[{"Protocol":"tcp","TargetPort":80,"PublishedPort":8080,"PublishMode":"ingress"},
                                {"Protocol":"tcp","TargetPort":81,"PublishedPort":8081,"PublishMode":"host"}]}},
          {"Endpoint":{"Spec":{}}}]"#;
        let got = swarm_ports(&serde_json::from_str(json).unwrap());
        let want = ((Protocol::Tcp, 8080), "127.0.0.1:8080".to_string());
        assert_eq!(got, [want]);
    }
}
