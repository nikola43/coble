//! Names for what is out of reach otherwise: `host.docker.internal` is the Mac's localhost, and
//! `<container>.coble.local` is a container on all its ports, whichever network it is in.
//!
//! Each name stands for an address in the VM's network that nobody has. nftables hands connections
//! to those addresses to `accept`, which connects them to where they should go.

use crate::{line, proto::PORT_HOST, pump, run, vsock_connect};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpListener, TcpStream, UdpSocket},
    os::fd::{AsRawFd, OwnedFd},
    sync::{Arc, OnceLock, RwLock},
    thread,
    time::Duration,
};

// The last number of an address. The Mac itself has 1, and the VM 2.
const MAC: u8 = 3;
const DNS: u8 = 4;
/// From here on, one for each container. The Mac numbers them.
const CONTAINERS: u8 = 128;
/// Above the ports that Linux picks for connections, and nobody's own.
const PORT: u16 = 65053;

struct Container {
    number: u8,
    ip: Ipv4Addr,
    /// The ports its image declares, for browsers that ask for port 80.
    ports: Vec<u16>,
    names: Vec<String>,
}

static NET: OnceLock<[u8; 3]> = OnceLock::new();
static TABLE: RwLock<Vec<Container>> = RwLock::new(Vec::new());

fn address(last: u8) -> Ipv4Addr {
    let [a, b, c] = *NET.get().unwrap_or(&[127, 0, 0]);
    Ipv4Addr::new(a, b, c, last)
}

/// The address that `--add-host name:host-gateway` means.
pub fn mac() -> Ipv4Addr {
    address(MAC)
}

/// `gateway` is the Mac, which resolves names for us.
pub fn start(gateway: Ipv4Addr) -> io::Result<()> {
    let [a, b, c, _] = gateway.octets();
    let _ = NET.set([a, b, c]);
    let tcp = TcpListener::bind(("0.0.0.0", PORT))?;
    let udp = Arc::new(UdpSocket::bind(("0.0.0.0", PORT))?);
    thread::spawn(move || {
        for client in tcp.incoming().flatten() {
            let _ = thread::Builder::new()
                .stack_size(128 << 10)
                .spawn(move || accept(client));
        }
    });
    thread::spawn(move || resolve(udp, SocketAddrV4::new(gateway, 53)));

    let ours = format!(
        "ip daddr {{ {}, {}, {}/25 }}",
        address(MAC),
        address(DNS),
        address(CONTAINERS)
    );
    let vm = address(2);
    let rules = format!(
        "table ip coble {{
           chain pre {{
             type nat hook prerouting priority -110
             {ours} meta l4proto tcp redirect to :{PORT}
             ip daddr {dns} udp dport 53 redirect to :{PORT}
           }}
           chain out {{
             type nat hook output priority -110
             {ours} meta l4proto tcp dnat to {vm}:{PORT}
             ip daddr {dns} udp dport 53 dnat to {vm}:{PORT}
           }}
         }}\n",
        dns = address(DNS)
    );
    fs::write("/run/coble.nft", rules)?;
    run("nft", &["-f", "/run/coble.nft"])?;
    // Answers the Mac when it looks for these addresses.
    let range = format!("{}/25", address(CONTAINERS));
    run("ip", &["route", "add", "local", &range, "dev", "lo"])?;
    // Containers get this one as well.
    fs::write("/etc/resolv.conf", format!("nameserver {}\n", address(DNS)))
}

/// Takes what the Mac says about the running containers: `<number> <ip> <port>,... <name> ...` per
/// line, up to an empty one. The ports and the names can be missing, but not the spaces.
pub fn set(client: &OwnedFd) -> io::Result<()> {
    let mut table = Vec::new();
    loop {
        let text = line(client)?;
        if text.is_empty() {
            break;
        }
        let bad = || io::Error::other(format!("bad container {text:?}"));
        let mut words = text.split(' ');
        let mut word = || words.next().ok_or_else(bad);
        table.push(Container {
            number: word()?.parse().map_err(|_| bad())?,
            ip: word()?.parse().map_err(|_| bad())?,
            ports: word()?.split(',').filter_map(|p| p.parse().ok()).collect(),
            names: words.map(str::to_ascii_lowercase).collect(),
        });
    }
    *TABLE.write().unwrap() = table;
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Connections

fn accept(client: TcpStream) {
    let _ = client.set_nodelay(true);
    let server = original_destination(&client).and_then(|to| match to.ip().octets()[3] {
        MAC => on_the_mac(to.port()),
        DNS => Ok(TcpStream::connect((address(1), to.port()))?.into()),
        number => in_container(number, to.port()),
    });
    match server {
        Ok(server) => pump(client.into(), server),
        // The closest to "connection refused" that is left once the connection stands.
        Err(_) => reset(client),
    }
}

/// Where the client wanted to go before nftables sent it here.
fn original_destination(client: &TcpStream) -> io::Result<SocketAddrV4> {
    const SO_ORIGINAL_DST: i32 = 80;
    // SAFETY: the kernel fills in at most `len` bytes of a plain struct.
    let to = unsafe {
        let mut to: libc::sockaddr_in = std::mem::zeroed();
        let mut len = size_of::<libc::sockaddr_in>() as libc::socklen_t;
        let out = (&raw mut to).cast();
        if libc::getsockopt(
            client.as_raw_fd(),
            libc::SOL_IP,
            SO_ORIGINAL_DST,
            out,
            &mut len,
        ) != 0
        {
            return Err(io::Error::last_os_error());
        }
        to
    };
    let ip = Ipv4Addr::from(u32::from_be(to.sin_addr.s_addr));
    Ok(SocketAddrV4::new(ip, u16::from_be(to.sin_port)))
}

fn on_the_mac(port: u16) -> io::Result<OwnedFd> {
    let mut mac = File::from(vsock_connect(PORT_HOST)?);
    mac.write_all(format!("{port}\n").as_bytes())?;
    mac.read_exact(&mut [0])?; // once it is connected
    Ok(mac.into())
}

fn in_container(number: u8, port: u16) -> io::Result<OwnedFd> {
    let (ip, declared) = {
        let table = TABLE.read().unwrap();
        let container = table.iter().find(|c| c.number == number);
        let container = container.ok_or_else(|| io::Error::other("no such container"))?;
        (container.ip, container.ports.clone())
    };
    let connect = |port| {
        let to = SocketAddr::from((ip, port));
        TcpStream::connect_timeout(&to, Duration::from_secs(10))
    };
    let mut server = connect(port);
    if port == 80 && server.is_err() {
        // The name alone is enough in a browser, then.
        server = declared
            .into_iter()
            .find_map(|port| connect(port).ok())
            .map_or(server, Ok);
    }
    let server = server?;
    let _ = server.set_nodelay(true);
    Ok(server.into())
}

fn reset(client: TcpStream) {
    let linger = libc::linger {
        l_onoff: 1,
        l_linger: 0,
    };
    let len = size_of::<libc::linger>() as libc::socklen_t;
    let (level, option) = (libc::SOL_SOCKET, libc::SO_LINGER);
    // SAFETY: a valid struct of that length, which the kernel copies.
    unsafe {
        libc::setsockopt(
            client.as_raw_fd(),
            level,
            option,
            (&raw const linger).cast(),
            len,
        )
    };
}

// ---------------------------------------------------------------------------------------------
// DNS

fn resolve(socket: Arc<UdpSocket>, mac: SocketAddrV4) {
    let mut query = [0; 4096];
    loop {
        let Ok((len, client)) = socket.recv_from(&mut query) else {
            continue;
        };
        let query = &query[..len];
        if let Some(reply) = answer(query) {
            let _ = socket.send_to(&reply, client);
            continue;
        }
        // ponytail: a thread per question that is on its way. One socket and a table of ids if
        // containers ever ask thousands of questions a second.
        let (socket, query) = (socket.clone(), query.to_vec());
        let _ = thread::Builder::new().stack_size(64 << 10).spawn(move || {
            let ask = || {
                let to_mac = UdpSocket::bind("0.0.0.0:0")?;
                to_mac.connect(mac)?;
                to_mac.set_read_timeout(Some(Duration::from_secs(10)))?;
                to_mac.send(&query)?;
                let mut reply = vec![0; 4096];
                let len = to_mac.recv(&mut reply)?;
                socket.send_to(&reply[..len], client)
            };
            ask()
        });
    }
}

/// The reply to a question about one of our names. None if it is not about one.
fn answer(query: &[u8]) -> Option<Vec<u8>> {
    let is_question = query.get(2)? & 0xf8 == 0 && query.get(4..6)? == [0, 1];
    if !is_question {
        return None;
    }
    let (mut name, mut at) = (String::new(), 12);
    loop {
        let len = *query.get(at)? as usize;
        at += 1;
        if len == 0 {
            break;
        }
        if len > 63 {
            return None;
        }
        if !name.is_empty() {
            name.push('.');
        }
        name.push_str(str::from_utf8(query.get(at..at + len)?).ok()?);
        at += len;
    }
    let kind = query.get(at..at + 4)?;
    let known = match name.to_ascii_lowercase() {
        name if matches!(
            &*name,
            "host.docker.internal" | "gateway.docker.internal" | "host.coble.internal"
        ) =>
        {
            Some(MAC)
        }
        name => {
            let name = name.strip_suffix(".coble.local")?;
            let table = TABLE.read().unwrap();
            let named = |c: &&Container| c.names.iter().any(|n| n == name);
            table.iter().find(named).map(|c| c.number)
        }
    };
    let mut reply = query[..at + 4].to_vec();
    reply[2] = 0x84 | query[2] & 1; // an authoritative reply
    reply[3] = if known.is_some() { 0x80 } else { 0x83 }; // or no such name
    reply[6..12].fill(0);
    if let (Some(number), [0, 1, 0, 1]) = (known, kind) {
        reply[7] = 1;
        reply.extend([0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 1, 0, 4]); // the same name, for a second
        reply.extend(address(number).octets());
    }
    Some(reply)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn question(name: &str, kind: u8) -> Vec<u8> {
        let mut q = vec![7, 7, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0];
        for label in name.split('.') {
            q.push(label.len() as u8);
            q.extend(label.as_bytes());
        }
        q.extend([0, 0, kind, 0, 1]);
        q
    }

    #[test]
    fn answers_only_for_our_names() {
        let _ = NET.set([10, 1, 2]);
        *TABLE.write().unwrap() = vec![Container {
            number: 130,
            ip: Ipv4Addr::LOCALHOST,
            ports: vec![],
            names: vec!["web".into(), "web.shop".into()],
        }];
        let ip = |name| answer(&question(name, 1)).map(|r| (r[3] & 15, r[r.len() - 4..].to_vec()));
        assert_eq!(ip("host.docker.internal"), Some((0, vec![10, 1, 2, 3])));
        assert_eq!(ip("Web.Shop.coble.local"), Some((0, vec![10, 1, 2, 130])));
        assert_eq!(ip("other.coble.local").map(|r| r.0), Some(3));
        assert_eq!(ip("example.com"), None);
        // An IPv6 question about a name that has only IPv4: no error, and no answer.
        let v6 = answer(&question("web.coble.local", 28)).unwrap();
        assert_eq!((v6[3] & 15, v6[7]), (0, 0));
        // Whatever is cut off or nonsense goes to the Mac.
        for len in 0..question("web.coble.local", 1).len() {
            assert_eq!(answer(&question("web.coble.local", 1)[..len]), None);
        }
    }
}
