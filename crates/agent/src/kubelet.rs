//! Docker's socket for the kubelet. It asks for the list of containers four times a second and for its images every few
//! seconds, and Docker works 1 to 200 ms for each answer. So the last answer is given again until something has changed.

use crate::DOCKER_SOCK;
use std::{
    collections::HashMap,
    io::{self, Read, Write},
    net::Shutdown,
    os::unix::net::{UnixListener, UnixStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering::SeqCst},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const SOCK: &str = "/run/kubelet-docker.sock";

struct Answer {
    change: u64,
    until: Instant,
    bytes: Vec<u8>,
}

/// Counts what can change an answer: Docker's events, and the kubelet's own orders.
static CHANGES: AtomicU64 = AtomicU64::new(0);
/// Whether the events arrive. Without them nothing is kept.
static LISTENING: AtomicBool = AtomicBool::new(false);
static ANSWERS: Mutex<Option<HashMap<String, Answer>>> = Mutex::new(None);

pub fn start() -> io::Result<()> {
    let listener = UnixListener::bind(SOCK)?;
    let small = || thread::Builder::new().stack_size(128 << 10);
    small().spawn(move || {
        // The first client is a cluster that starts. Without one, all of this costs nothing.
        let mut idle = true;
        for client in listener.incoming().flatten() {
            if std::mem::take(&mut idle) {
                let _ = small().spawn(|| {
                    loop {
                        if let Err(e) = events() {
                            eprintln!("coble-agent: kubelet: {e}");
                        }
                        LISTENING.store(false, SeqCst);
                        CHANGES.fetch_add(1, SeqCst);
                        thread::sleep(Duration::from_secs(1));
                    }
                });
            }
            let _ = small().spawn(|| connection(client));
        }
    })?;
    Ok(())
}

fn ask(target: &str) -> io::Result<UnixStream> {
    let mut engine = UnixStream::connect(DOCKER_SOCK)?;
    write!(
        engine,
        "GET {target} HTTP/1.1\r\nHost: docker\r\nConnection: close\r\n\r\n"
    )?;
    Ok(engine)
}

/// Returns when Docker ends.
fn events() -> io::Result<()> {
    // From this second on, so that none is missed before Docker has begun to send.
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    // Everything that happens to containers and images but `exec_*`, `top` and the like, which a health check causes all
    // the time.
    let events = "create start die stop kill oom destroy rename pause unpause restart update \
                  tag untag delete pull load import prune";
    let mut engine = ask(&format!(
        "/events?since={now}&filters=%7B%22type%22:%5B%22container%22,%22image%22%5D,%22event%22:%5B%22{}%22%5D%7D",
        events
            .split_whitespace()
            .collect::<Vec<_>>()
            .join("%22,%22")
    ))?;
    let mut some = [0; 4096];
    let n = engine.read(&mut some)?;
    if !some[..n].starts_with(b"HTTP/1.1 200 ") {
        return Err(io::Error::other(String::from_utf8_lossy(&some[..n])));
    }
    LISTENING.store(true, SeqCst);
    while engine.read(&mut some)? > 0 {
        CHANGES.fetch_add(1, SeqCst);
    }
    Ok(())
}

/// What Docker has answered not more than `age` ago, or answers now.
fn answer(target: &str, age: Duration) -> io::Result<Vec<u8>> {
    let change = CHANGES.load(SeqCst);
    let current = |a: &Answer| a.change == change && Instant::now() < a.until;
    if let Some(a) = ANSWERS.lock().unwrap().get_or_insert_default().get(target)
        && current(a)
    {
        return Ok(a.bytes.clone());
    }
    let until = Instant::now() + age;
    let mut bytes = Vec::new();
    ask(target)?.read_to_end(&mut bytes)?;
    // The kubelet's connection stays open.
    const CLOSE: &[u8] = b"Connection: close\r\n";
    if let Some(at) = bytes.windows(CLOSE.len()).position(|w| w == CLOSE) {
        bytes.drain(at..at + CLOSE.len());
    }
    if LISTENING.load(SeqCst) && bytes.starts_with(b"HTTP/1.1 200 ") {
        let mut answers = ANSWERS.lock().unwrap();
        let answers = answers.get_or_insert_default();
        answers.retain(|_, a| current(a));
        answers.insert(
            target.into(),
            Answer {
                change,
                until,
                bytes: bytes.clone(),
            },
        );
    }
    Ok(bytes)
}

struct Request<'a> {
    method: &'a str,
    target: &'a str,
    body: u64,
    /// The end of this request can't be told, or what follows is no HTTP.
    raw: bool,
}

fn parse(head: &str) -> Option<Request<'_>> {
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let (method, target) = (first.next()?, first.next()?);
    let (mut body, mut raw) = (0, false);
    for (name, value) in lines.filter_map(|l| l.split_once(':')) {
        match name.to_ascii_lowercase().as_str() {
            "content-length" => body = value.trim().parse().ok()?,
            "transfer-encoding" | "upgrade" => raw = true,
            _ => {}
        }
    }
    Some(Request {
        method,
        target,
        body,
        raw,
    })
}

/// How long an answer to this request may be given again if nothing changes, in case that Docker loses one of its events.
/// None if it has to come from Docker each time. An image is only kept by its ID: a name can stand for another one soon.
fn keeps(r: &Request) -> Option<Duration> {
    if r.method != "GET" || r.raw || r.body != 0 {
        return None;
    }
    let path = r.target.split('?').next()?;
    let mut parts = path.split('/').skip(1).peekable();
    parts.next_if(|part| {
        part.starts_with('v') && part[1..].starts_with(|c: char| c.is_ascii_digit())
    });
    match parts.collect::<Vec<_>>()[..] {
        ["containers", "json"] => Some(Duration::from_secs(30)),
        ["images", "json"] => Some(Duration::from_secs(300)),
        ["images", id, "json"] if id.starts_with("sha256:") && id.len() == 7 + 64 => {
            Some(Duration::from_secs(300))
        }
        _ => None,
    }
}

fn connection(client: UnixStream) {
    let run = || -> io::Result<()> {
        let engine = UnixStream::connect(DOCKER_SOCK)?;
        let ordered = Arc::new(AtomicBool::new(false));
        let (mut from, mut to, done) = (engine.try_clone()?, client.try_clone()?, ordered.clone());
        let back = thread::Builder::new()
            .stack_size(128 << 10)
            .spawn(move || {
                let mut some = [0; 16 << 10];
                while let Ok(n @ 1..) = from.read(&mut some) {
                    // An order is answered once it has been carried out, or has failed, which is no event.
                    if done.swap(false, SeqCst) {
                        CHANGES.fetch_add(1, SeqCst);
                    }
                    if to.write_all(&some[..n]).is_err() {
                        let _ = from.shutdown(Shutdown::Both);
                        break;
                    }
                }
                let _ = to.shutdown(Shutdown::Write);
            })?;
        let sent = requests(&client, &engine, &ordered);
        let _ = engine.shutdown(if sent.is_ok() {
            Shutdown::Write
        } else {
            Shutdown::Both
        });
        let _ = back.join();
        sent
    };
    if let Err(e) = run() {
        eprintln!("coble-agent: kubelet: {e}");
    }
}

/// Passes requests on, except those with a kept answer. The kubelet's program sends the next request on a connection only when
/// it has all of the last answer, so the two sources of answers don't mix.
fn requests(
    mut client: &UnixStream,
    mut engine: &UnixStream,
    ordered: &AtomicBool,
) -> io::Result<()> {
    let (mut got, mut some) = (Vec::new(), [0; 16 << 10]);
    loop {
        let Some(end) = got
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .map(|at| at + 4)
        else {
            match client.read(&mut some)? {
                0 => return Ok(()),
                _ if got.len() > 1 << 20 => return Err(io::ErrorKind::InvalidData.into()),
                n => got.extend(&some[..n]),
            }
            continue;
        };
        let head = std::str::from_utf8(&got[..end]).map_err(io::Error::other)?;
        let request = parse(head).ok_or(io::ErrorKind::InvalidData)?;
        if let Some(age) = keeps(&request) {
            client.write_all(&answer(request.target, age)?)?;
            got.drain(..end);
            continue;
        }
        if !matches!(request.method, "GET" | "HEAD") {
            ordered.store(true, SeqCst);
            CHANGES.fetch_add(1, SeqCst);
        }
        let (raw, all) = (request.raw, end as u64 + request.body);
        let here = all.min(got.len() as u64) as usize;
        engine.write_all(&got[..if raw { got.len() } else { here }])?;
        if raw {
            return io::copy(&mut client, &mut engine).map(drop);
        }
        got.drain(..here);
        io::copy(&mut client.take(all - here as u64), &mut engine)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_only_what_the_events_cover() {
        let kept = |first: &str, more: &str| {
            let head = format!("{first} HTTP/1.1\r\nHost: x\r\n{more}\r\n");
            keeps(&parse(&head).unwrap()).is_some()
        };
        let id = format!("sha256:{}", "4f".repeat(32));
        for (yes, first) in [
            (true, "GET /v1.52/containers/json?all=1&filters=%7B%7D"),
            (true, "GET /containers/json"),
            (true, "GET /v1.44/images/json?all=1&shared-size=1"),
            (true, &format!("GET /v1.44/images/{id}/json")),
            (false, "GET /v1.44/images/nginx:alpine/json"),
            (false, "GET /v1.44/images/sha256:4f/json"),
            (false, "GET /v1.44/containers/4f/json"),
            (false, "GET /v1.44/containers/images/json"), // a container called `images`
            (false, "GET /v1.44/version"),
            (false, "POST /v1.52/containers/json"),
        ] {
            assert_eq!(kept(first, ""), yes, "{first}");
        }
        assert!(!kept("GET /v1.52/containers/json", "Upgrade: tcp\r\n"));
        assert!(!kept("GET /v1.52/containers/json", "Content-Length: 2\r\n"));
    }

    #[test]
    fn reads_requests() {
        let create =
            parse("POST /v1.52/containers/create HTTP/1.1\r\nContent-Length: 12\r\n\r\n").unwrap();
        assert_eq!(
            (create.method, create.body, create.raw),
            ("POST", 12, false)
        );
        assert!(parse("GET / HTTP/1.1\r\nContent-Length: x\r\n\r\n").is_none());
        assert!(
            parse("POST /build HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n")
                .unwrap()
                .raw
        );
    }
}
