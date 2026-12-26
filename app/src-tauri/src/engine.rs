//! The engine's life seen from the app: is it awake, wake it, put it to sleep, follow its events.
//!
//! Looking must never wake it. `vm.sock` only answers while the VM runs, so everything passive uses
//! that; `docker.sock` starts the VM and is used only for something the person asked for.

use crate::{docker, shell};
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::HashMap,
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::{fs::DirBuilderExt, net::UnixStream},
    },
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        Mutex,
        atomic::{
            AtomicBool, AtomicU32,
            Ordering::{Relaxed, SeqCst},
        },
    },
    time::Duration,
};
use tauri::{AppHandle, Emitter, Manager};
use tokio::{process::Command, sync::mpsc::UnboundedSender, task::AbortHandle};

#[path = "../../../crates/coble/src/status.rs"]
pub mod status;

#[derive(Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Asleep,
    Starting,
    Running,
    Stopping,
}

pub struct Engine {
    pub home: PathBuf,
    state: Mutex<State>,
    /// The watcher is connected to a running engine.
    live: AtomicBool,
    /// Held while `coble up` or `coble down` runs: silence does not mean asleep yet.
    busy: tokio::sync::Mutex<()>,
    next: AtomicU32,
    open: Mutex<HashMap<u32, Open>>,
}

/// A stream the page is reading. A terminal also has a way in.
struct Open {
    task: AbortHandle,
    input: Option<UnboundedSender<Vec<u8>>>,
}

impl Engine {
    pub fn new() -> io::Result<Self> {
        let home = match std::env::var_os("COBLE_HOME") {
            Some(home) => PathBuf::from(home),
            None => PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".coble"),
        };
        // Same mode as the engine uses: the Docker socket in here is root on every shared folder.
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&home)?;
        Ok(Self {
            home,
            state: Mutex::new(State::Asleep),
            live: AtomicBool::new(false),
            busy: tokio::sync::Mutex::default(),
            next: AtomicU32::new(1),
            open: Mutex::default(),
        })
    }

    #[cfg(test)]
    pub fn for_test(home: PathBuf) -> Self {
        Self {
            home,
            state: Mutex::new(State::Asleep),
            live: AtomicBool::new(false),
            busy: tokio::sync::Mutex::default(),
            next: AtomicU32::new(1),
            open: Mutex::default(),
        }
    }

    pub fn state(&self) -> State {
        *self.state.lock().unwrap()
    }

    /// The guest's address, from the same setting the engine reads.
    pub fn address(&self) -> String {
        let config = fs::read_to_string(self.home.join("config.json")).unwrap_or_default();
        let config: Value = serde_json::from_str(&config).unwrap_or_default();
        format!("{}.2", config["subnet"].as_str().unwrap_or("192.168.217"))
    }

    pub fn keep(&self, task: AbortHandle, input: Option<UnboundedSender<Vec<u8>>>) -> u32 {
        let id = self.next.fetch_add(1, Relaxed);
        self.open.lock().unwrap().insert(id, Open { task, input });
        id
    }

    pub fn type_keys(&self, id: u32, keys: Vec<u8>) {
        let open = self.open.lock().unwrap();
        if let Some(input) = open.get(&id).and_then(|open| open.input.as_ref()) {
            let _ = input.send(keys);
        }
    }

    pub fn close(&self, id: u32) {
        if let Some(open) = self.open.lock().unwrap().remove(&id) {
            open.task.abort();
        }
    }

    pub fn close_all(&self) -> usize {
        let open = std::mem::take(&mut *self.open.lock().unwrap());
        open.values().for_each(|open| open.task.abort());
        open.len()
    }

    /// Runs the engine's own command line, which sits next to the app's binary.
    async fn cli(&self, verb: &str) -> Result<(), String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let out = Command::new(exe.with_file_name("coble"))
            .arg(verb)
            .env("COBLE_HOME", &self.home)
            .env("PATH", crate::host::path())
            .stdin(Stdio::null())
            .output()
            .await
            .map_err(|e| format!("The engine is missing from the app: {e}"))?;
        if out.status.success() {
            return Ok(());
        }
        // Hints, such as a missing docker command, come before the error itself.
        let text = String::from_utf8_lossy(&out.stderr);
        let why = text.rsplit("Error: ").next().unwrap_or_default().trim();
        let what = if verb == "up" { "start" } else { "stop" };
        Err(format!("The engine did not {what}: {why}"))
    }

    pub async fn power(&self, app: &AppHandle, on: bool) -> Result<(), String> {
        let _busy = self.busy.lock().await;
        let live = || self.live.load(SeqCst);
        let (doing, verb) = if on {
            (State::Starting, "up")
        } else {
            (State::Stopping, "down")
        };
        // `up` also brings back a missing socket while the engine runs. There is nothing to see then.
        if !(on && live()) {
            set_state(app, doing);
        }
        let done = self.cli(verb).await;
        let end = match (on, &done) {
            (false, Ok(())) => State::Asleep,
            _ if live() => State::Running,
            (true, Ok(())) => State::Starting,
            _ => State::Asleep,
        };
        set_state(app, end);
        if end == State::Starting && live() {
            set_state(app, State::Running); // the watcher noticed between the two lines above
        }
        done
    }

    pub async fn call(
        &self,
        app: &AppHandle,
        wake: bool,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> Result<docker::Reply, String> {
        let socket = self.home.join(if wake { "docker.sock" } else { "vm.sock" });
        let mut reply = docker::request(&socket, method, path, body).await;
        use io::ErrorKind::{ConnectionRefused, NotFound};
        match &reply {
            Err(e) if !wake && absent(e) => return Err("asleep".into()),
            // Nobody listens: never set up on this Mac, or removed. `up` registers the socket. A
            // connection that breaks later is not tried again, because the request may have been
            // carried out, or the person has just stopped the engine.
            Err(e) if wake && matches!(e.kind(), NotFound | ConnectionRefused) => {
                self.power(app, true).await?;
                reply = docker::request(&socket, method, path, body).await;
            }
            _ => {}
        }
        reply.map_err(|e| format!("The engine did not answer: {e}"))
    }
}

fn absent(e: &io::Error) -> bool {
    use io::ErrorKind::*;
    matches!(
        e.kind(),
        NotFound | ConnectionRefused | ConnectionReset | UnexpectedEof | BrokenPipe
    )
}

fn set_state(app: &AppHandle, new: State) {
    let engine = app.state::<Engine>();
    let old = std::mem::replace(&mut *engine.state.lock().unwrap(), new);
    if old != new {
        let _ = app.emit("engine", new);
        if new != State::Running {
            shell::show_tray(app, new, &[]);
        }
    }
}

/// Follows the engine for as long as the app lives. Asleep, this thread waits in the kernel for a
/// socket to appear in the engine's folder, so nothing polls.
pub fn watch(app: AppHandle) {
    let run = move || {
        let engine = app.state::<Engine>();
        let folder = Folder::watch(&engine.home);
        let (mut unanswered, mut refused) = (0, 0);
        loop {
            // A connection made while the VM boots can be accepted and then never answered, so the
            // first tries give up early.
            let patience = Duration::from_millis(250 << unanswered.min(4));
            let answer = follow(&app, &engine.home, patience);
            engine.live.store(false, SeqCst);
            match answer {
                Ok(true) => (unanswered, refused) = (0, 0),
                Ok(false) => {
                    unanswered += 1;
                    if engine.state() == State::Asleep {
                        set_state(&app, State::Starting);
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(_) => {
                    unanswered = 0;
                    if engine.busy.try_lock().is_ok() {
                        set_state(&app, State::Asleep);
                    }
                    // A socket's file is there a moment before anyone listens on it, so after a
                    // change it is worth a few more tries.
                    let short = (refused < 60).then_some(Duration::from_millis(50));
                    let changed = match &folder {
                        Ok(folder) => folder.wait(short),
                        Err(_) => {
                            std::thread::sleep(Duration::from_secs(5));
                            true
                        }
                    };
                    refused = if changed { 0 } else { refused + 1 };
                }
            }
        }
    };
    let thread = std::thread::Builder::new().name("engine-watch".into());
    thread.spawn(run).expect("starting a thread");
}

/// `Err`: nobody listens. `Ok(false)`: no answer. `Ok(true)`: was followed until the VM stopped.
fn follow(app: &AppHandle, home: &Path, patience: Duration) -> io::Result<bool> {
    // Only what changes a list. Our own `exec`s and health checks would be noise.
    const FILTERS: &str = "/events?filters=%7B%22type%22%3A%5B%22container%22%2C%22image%22%2C%22volume%22%2C%22network%22%5D%2C%22event%22%3A%5B%22create%22%2C%22start%22%2C%22die%22%2C%22destroy%22%2C%22rename%22%2C%22pause%22%2C%22unpause%22%2C%22health_status%22%2C%22pull%22%2C%22tag%22%2C%22untag%22%2C%22delete%22%2C%22load%22%2C%22import%22%2C%22connect%22%2C%22disconnect%22%2C%22remove%22%2C%22prune%22%5D%7D";
    let mut events = open(home, FILTERS, patience)?;
    let mut line = Vec::new();
    let _ = events.read_until(b'\n', &mut line);
    if line.split(|&b| b == b' ').nth(1) != Some(b"200") {
        return Ok(false);
    }
    app.state::<Engine>().live.store(true, SeqCst);
    set_state(app, State::Running);

    let mut stale = true;
    line.clear();
    loop {
        // A burst of events (compose up) becomes one refresh of the tray.
        let quiet = stale.then_some(Duration::from_millis(200));
        events.get_ref().set_read_timeout(quiet)?;
        match events.read_until(b'\n', &mut line) {
            Ok(0) => return Ok(true),
            Ok(_) => {
                if let Ok(event) = serde_json::from_slice::<Value>(&line) {
                    let kind = event["Type"].as_str().unwrap_or_default();
                    stale |= kind == "container";
                    let _ = app.emit("changed", kind);
                }
                line.clear();
            }
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                stale = false;
                shell::show_tray(app, State::Running, &running(home).unwrap_or_default());
            }
            Err(_) => return Ok(true),
        }
    }
}

fn open(home: &Path, path: &str, patience: Duration) -> io::Result<BufReader<UnixStream>> {
    let mut s = UnixStream::connect(home.join("vm.sock"))?;
    s.set_read_timeout(Some(patience))?;
    let _ = s.write_all(format!("GET {path} HTTP/1.0\r\nHost: coble\r\n\r\n").as_bytes());
    Ok(BufReader::new(s))
}

pub struct Running {
    pub id: String,
    /// The page that lists it.
    pub page: &'static str,
    pub name: String,
    pub ports: Vec<u16>,
}

fn running(home: &Path) -> io::Result<Vec<Running>> {
    let mut reply = String::new();
    let patience = Duration::from_secs(10);
    open(home, "/containers/json", patience)?.read_to_string(&mut reply)?;
    let body = reply.split_once("\r\n\r\n").map_or("", |(_, body)| body);
    let list: Vec<Value> = serde_json::from_str(body)?;
    let hidden = ["io.kubernetes.pod.namespace", "dev.coble.kubernetes"];
    let mut list: Vec<_> = list
        .iter()
        .filter(|c| hidden.iter().all(|label| c["Labels"].get(label).is_none()))
        .map(|c| {
            let ports = c["Ports"].as_array().into_iter().flatten();
            let mut ports: Vec<_> = ports
                .filter(|p| p["Type"] == "tcp")
                .filter_map(|p| p["PublicPort"].as_u64()?.try_into().ok())
                .collect();
            ports.sort_unstable();
            ports.dedup();
            let name = c["Names"][0]
                .as_str()
                .unwrap_or("?")
                .trim_start_matches('/');
            let machine = c["Labels"].get("dev.coble.machine").is_some();
            Running {
                id: c["Id"].as_str().unwrap_or_default().into(),
                page: if machine { "machines" } else { "containers" },
                name: name.into(),
                ports,
            }
        })
        .collect();
    list.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(list)
}

/// Wakes up when an entry appears in or disappears from a folder.
struct Folder {
    queue: OwnedFd,
    _dir: fs::File,
}

impl Folder {
    fn watch(path: &Path) -> io::Result<Self> {
        let dir = fs::File::open(path)?;
        // SAFETY: plain kqueue calls on descriptors this value owns.
        unsafe {
            let queue = libc::kqueue();
            if queue < 0 {
                return Err(io::Error::last_os_error());
            }
            let queue = OwnedFd::from_raw_fd(queue);
            let mut change: libc::kevent = std::mem::zeroed();
            change.ident = dir.as_raw_fd() as usize;
            change.filter = libc::EVFILT_VNODE;
            change.flags = libc::EV_ADD | libc::EV_CLEAR;
            change.fflags = libc::NOTE_WRITE;
            let null = std::ptr::null_mut();
            if libc::kevent(queue.as_raw_fd(), &change, 1, null, 0, null.cast()) < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(Self { queue, _dir: dir })
        }
    }

    /// Whether something changed, before the time was up or since the last call.
    fn wait(&self, limit: Option<Duration>) -> bool {
        let limit = limit.map(|l| libc::timespec {
            tv_sec: l.as_secs() as i64,
            tv_nsec: l.subsec_nanos().into(),
        });
        let limit = limit.as_ref().map_or(std::ptr::null(), std::ptr::from_ref);
        // SAFETY: room for one event, and a limit that outlives the call.
        unsafe {
            let mut event: libc::kevent = std::mem::zeroed();
            let fd = self.queue.as_raw_fd();
            libc::kevent(fd, std::ptr::null(), 0, &mut event, 1, limit) > 0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_reports_changes_once() {
        let dir = std::env::temp_dir().join(format!("coble-app-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let folder = Folder::watch(&dir).unwrap();
        let soon = Some(Duration::from_millis(20));
        assert!(!folder.wait(soon));
        fs::write(dir.join("vm.sock"), "").unwrap();
        assert!(folder.wait(None));
        assert!(!folder.wait(soon));
        fs::remove_dir_all(&dir).unwrap();
    }
}
