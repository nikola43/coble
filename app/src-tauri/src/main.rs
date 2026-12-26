//! Coble's desktop app. It is only a view: the engine runs, sleeps and wakes without it.

mod docker;
mod engine;
mod files;
mod host;
#[cfg(debug_assertions)]
mod probe;
mod shell;

use docker::Decoder;
use engine::{Engine, status};
use objc2_foundation::{NSString, NSUserDefaults, ns_string};
use serde::Serialize;
use serde_json::{Value, json};
use std::{fs, io::Write, os::unix::fs::OpenOptionsExt, time::Duration};
use tauri::{
    ActivationPolicy, AppHandle, Manager, RunEvent, State, WindowEvent,
    ipc::{Channel, InvokeResponseBody, Response},
};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};

/// What the page needs to know once, when it opens.
#[tauri::command]
fn ready(engine: State<Engine>, pending: State<shell::Pending>) -> Value {
    let settings = NSUserDefaults::standardUserDefaults();
    json!({
        "page": settings.stringForKey(ns_string!("page")).map(|s| s.to_string()),
        "sidebar": !settings.boolForKey(ns_string!("hide-sidebar")),
        "state": engine.state(),
        "action": pending.0.lock().unwrap().take(),
        "address": engine.address(),
        "user": std::env::var("USER").unwrap_or_default(),
        // SAFETY: always succeeds.
        "uid": unsafe { libc::getuid() },
        "home": std::env::var("HOME").unwrap_or_default(),
        "engineHome": engine.home,
        "cli": std::env::current_exe().unwrap_or_default().with_file_name("coble"),
    })
}

/// What the window should look like next time. The page itself has only a temporary store.
#[tauri::command]
fn remember(page: &str, sidebar: bool) {
    let settings = NSUserDefaults::standardUserDefaults();
    // SAFETY: a string is one of the types that settings can hold.
    unsafe { settings.setObject_forKey(Some(&NSString::from_str(page)), ns_string!("page")) };
    settings.setBool_forKey(!sidebar, ns_string!("hide-sidebar"));
}

/// Memory and processor time of the engine as the Mac sees them.
#[tauri::command(async)]
fn status(engine: State<Engine>) -> Result<Value, String> {
    let found = status::query(&engine.home).map_err(|e| e.to_string())?;
    Ok(found.map_or(
        Value::Null,
        |s| json!({ "bytes": s.bytes, "containers": s.containers, "cpu": cpu_seconds(s.pid) }),
    ))
}

#[allow(deprecated)] // libc points to another crate for `mach_timebase_info`, for this one call
fn cpu_seconds(pid: i32) -> f64 {
    // SAFETY: the flavor matches the struct passed; the timebase call only writes its argument.
    unsafe {
        let mut info: libc::rusage_info_v2 = std::mem::zeroed();
        let mut base: libc::mach_timebase_info = std::mem::zeroed();
        libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V2, (&raw mut info).cast());
        libc::mach_timebase_info(&mut base);
        let ticks = (info.ri_user_time + info.ri_system_time) as f64;
        ticks * f64::from(base.numer) / f64::from(base.denom.max(1)) / 1e9
    }
}

#[tauri::command]
async fn power(app: AppHandle, engine: State<'_, Engine>, on: bool) -> Result<(), String> {
    engine.power(&app, on).await
}

/// One request to the engine. The reply is passed on as it came, without parsing it twice.
#[tauri::command]
async fn docker(
    app: AppHandle,
    engine: State<'_, Engine>,
    method: String,
    path: String,
    body: Option<Value>,
    wake: bool,
) -> Result<Response, String> {
    let reply = engine
        .call(&app, wake, &method, &path, body.as_ref())
        .await?;
    let text = reply.text().await?;
    let json = if text.trim().is_empty() {
        "null".into()
    } else {
        text
    };
    Ok(Response::new(InvokeResponseBody::Json(json)))
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "lowercase")]
enum Chunk {
    Out(String),
    Err(String),
    End(Option<String>),
}

/// A reply that keeps coming: logs, statistics, pull progress, output of a command.
#[tauri::command]
async fn stream(
    app: AppHandle,
    engine: State<'_, Engine>,
    method: String,
    path: String,
    body: Option<Value>,
    wake: bool,
    on: Channel<Chunk>,
) -> Result<u32, String> {
    let mut reply = engine
        .call(&app, wake, &method, &path, body.as_ref())
        .await?;
    if reply.status >= 400 {
        return Err(reply.text().await.err().unwrap_or_default());
    }
    let task = tokio::spawn(async move {
        let mut decoder = Decoder::new(reply.framed);
        let mut buf = vec![0; 64 << 10];
        let end = loop {
            match reply.body.read(&mut buf).await {
                Ok(0) => break None,
                Err(e) => break Some(e.to_string()),
                Ok(n) => {
                    for (stderr, text) in decoder.push(&buf[..n]) {
                        let chunk = if stderr {
                            Chunk::Err(text)
                        } else {
                            Chunk::Out(text)
                        };
                        if on.send(chunk).is_err() {
                            return;
                        }
                    }
                }
            }
            // The page draws at most this often. A flood of logs waits in the container's pipe
            // instead of filling memory here.
            tokio::time::sleep(Duration::from_millis(30)).await;
        };
        let _ = on.send(Chunk::End(end));
    });
    Ok(engine.keep(task.abort_handle(), None))
}

/// Runs a command in a container and returns everything it printed.
#[tauri::command]
async fn exec(
    app: AppHandle,
    engine: State<'_, Engine>,
    container: String,
    cmd: Vec<String>,
) -> Result<Value, String> {
    let options = json!({ "AttachStdout": true, "AttachStderr": true, "Cmd": cmd });
    let (id, mut reply) = start(&app, &engine, false, &container, options).await?;
    let mut decoder = Decoder::new(reply.framed);
    let (mut out, mut err, mut buf) = (String::new(), String::new(), vec![0; 64 << 10]);
    loop {
        let n = reply.body.read(&mut buf).await.map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        for (stderr, text) in decoder.push(&buf[..n]) {
            if stderr { &mut err } else { &mut out }.push_str(&text);
        }
    }
    let path = format!("/exec/{id}/json");
    let info = engine.call(&app, false, "GET", &path, None).await?;
    let info: Value = serde_json::from_str(&info.text().await?).map_err(|e| e.to_string())?;
    Ok(json!({ "code": info["ExitCode"], "out": out, "err": err }))
}

/// Creates and starts an `exec`. Returns its id and its output.
async fn start(
    app: &AppHandle,
    engine: &Engine,
    wake: bool,
    container: &str,
    options: Value,
) -> Result<(String, docker::Reply), String> {
    let path = format!("/containers/{container}/exec");
    let made = engine
        .call(app, wake, "POST", &path, Some(&options))
        .await?;
    let made: Value = serde_json::from_str(&made.text().await?).map_err(|e| e.to_string())?;
    let id = made["Id"].as_str().unwrap_or_default().to_string();
    let path = format!("/exec/{id}/start");
    let run = json!({ "Detach": false, "Tty": options["Tty"] == true });
    let reply = engine.call(app, wake, "POST", &path, Some(&run)).await?;
    if reply.status >= 400 {
        return Err(reply.text().await.err().unwrap_or_default());
    }
    Ok((id, reply))
}

/// Docker leaves a shell running when its terminal goes away, so leaving has to end it.
struct Hangup {
    app: AppHandle,
    container: String,
    pid: u32,
}

impl Drop for Hangup {
    fn drop(&mut self) {
        let (app, container) = (self.app.clone(), std::mem::take(&mut self.container));
        let cmd = vec![
            "/bin/sh".into(),
            "-c".into(),
            format!("kill -HUP {}", self.pid),
        ];
        tauri::async_runtime::spawn(async move {
            let _ = exec(app.clone(), app.state(), container, cmd).await;
        });
    }
}

/// Opens a shell in a container for a terminal on the page: raw bytes, then `null` at the end.
/// With a `user` it is their login shell, otherwise the best shell the image has.
#[tauri::command]
async fn terminal(
    app: AppHandle,
    engine: State<'_, Engine>,
    container: String,
    user: String,
    on: Channel<InvokeResponseBody>,
) -> Result<Value, String> {
    const MARK: &str = "\x1b]7770;";
    let shell = if user.is_empty() {
        "command -v bash >/dev/null && exec bash; exec sh"
    } else {
        "cd; s=$(getent passwd \"$(id -u)\" | cut -d: -f7); exec \"${s:-sh}\" -l"
    };
    let options = json!({
        "AttachStdin": true, "AttachStdout": true, "AttachStderr": true, "Tty": true,
        "User": user,
        "Env": ["TERM=xterm-256color", "COLORTERM=truecolor"],
        // The shell first tells its process id, for `Hangup`.
        "Cmd": ["/bin/sh", "-c", format!("printf '{MARK}%d\\007' $$; {shell}")],
    });
    // Through the waking socket: an open terminal counts as use, so the VM stays up.
    let (exec, mut reply) = start(&app, &engine, true, &container, options).await?;
    let mut first = Vec::new();
    let read = reply.body.read_until(7, &mut first).await;
    read.map_err(|e| e.to_string())?;
    let pid = str::from_utf8(&first).ok().and_then(|text| {
        let pid = text.strip_prefix(MARK)?.strip_suffix('\x07')?;
        pid.parse().ok()
    });
    let Some(pid) = pid else {
        // No shell has started, so what came is the reason.
        let _ = reply.body.read_to_end(&mut first).await;
        return Err(String::from_utf8_lossy(&first).trim().to_string());
    };
    let hangup = Hangup {
        app: app.clone(),
        container,
        pid,
    };
    let (mut from, mut to) = tokio::io::split(reply.body);
    let (input, mut typed) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();
    let task = tokio::spawn(async move {
        let hangup = hangup;
        let mut buf = vec![0; 32 << 10];
        loop {
            tokio::select! {
                read = from.read(&mut buf) => match read {
                    Ok(n) if n > 0 => {
                        if on.send(InvokeResponseBody::Raw(buf[..n].to_vec())).is_err() {
                            return;
                        }
                        if n == buf.len() {
                            tokio::time::sleep(Duration::from_millis(8)).await; // let it draw
                        }
                    }
                    _ => break,
                },
                Some(keys) = typed.recv() => if to.write_all(&keys).await.is_err() { break },
            }
        }
        std::mem::forget(hangup); // it ended by itself
        let _ = on.send(InvokeResponseBody::Json("null".into()));
    });
    Ok(json!({ "id": engine.keep(task.abort_handle(), Some(input)), "exec": exec }))
}

#[tauri::command]
fn type_keys(engine: State<Engine>, id: u32, keys: String) {
    engine.type_keys(id, keys.into_bytes());
}

#[tauri::command]
fn close(engine: State<Engine>, id: u32) {
    engine.close(id);
}

/// Kept in the engine's folder. `~/.kube/config` belongs to the person and is never edited.
#[tauri::command]
fn write_kubeconfig(engine: State<Engine>, text: String) -> Result<String, String> {
    let path = engine.home.join("kubeconfig");
    let write = || -> std::io::Result<()> {
        let mut options = fs::OpenOptions::new();
        let options = options.create(true).write(true).truncate(true).mode(0o600);
        options.open(&path)?.write_all(text.as_bytes())
    };
    write().map_err(|e| e.to_string())?;
    Ok(path.to_string_lossy().into_owned())
}

fn main() {
    let engine = Engine::new().expect("creating the Coble folder");
    let app = tauri::Builder::default()
        .manage(engine)
        .manage(shell::Pending::default())
        .invoke_handler(tauri::generate_handler![
            ready,
            remember,
            status,
            power,
            docker,
            stream,
            exec,
            terminal,
            type_keys,
            close,
            write_kubeconfig,
            files::files,
            files::preview,
            files::save,
            host::settings,
            host::change_settings,
            host::open_settings,
            host::builds,
            host::usb,
            host::open_port,
            host::reveal,
            #[cfg(debug_assertions)]
            probe::probe_result,
        ])
        .activate_ignoring_other_apps(false)
        .setup(|app| {
            let handle = &app.handle().clone();
            // `--hidden` starts with only the menu-bar icon, for a login item.
            if std::env::args().any(|a| a == "--hidden") {
                app.set_activation_policy(ActivationPolicy::Accessory);
            } else {
                // First, because the web view's own processes start while the rest is made.
                shell::create(handle)?;
            }
            app.set_menu(shell::menu(handle)?)?;
            app.on_menu_event(|app, event| shell::on_menu(app, event.id().as_ref()));
            shell::tray(handle)?;
            engine::watch(handle.clone());
            #[cfg(debug_assertions)]
            probe::listen(handle.clone());
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("building the app");

    app.run(|app, event| match event {
        // The last window closing is not the end: the menu-bar icon stays.
        RunEvent::ExitRequested {
            api, code: None, ..
        } => api.prevent_exit(),
        RunEvent::WindowEvent {
            event: WindowEvent::CloseRequested { .. },
            ..
        } => shell::closing(app),
        RunEvent::WindowEvent {
            event: WindowEvent::Destroyed,
            ..
        } => {
            app.state::<Engine>().close_all();
            let _ = app.set_activation_policy(ActivationPolicy::Accessory);
            shell::closed(app);
        }
        // Gives open shells the moment they need to hang up.
        RunEvent::Exit if app.state::<Engine>().close_all() > 0 => {
            std::thread::sleep(Duration::from_millis(300));
        }
        RunEvent::Reopen {
            has_visible_windows: false,
            ..
        } => shell::open(app, None),
        _ => {}
    });
}
