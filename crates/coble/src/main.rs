//! `coble`: Linux containers on macOS in one small process that disappears when idle.

mod config;
mod daemon;
mod names;
mod net;
mod status;
mod vm;
mod watch;

use anyhow::{Context, Result, bail};
use config::Config;
use std::{
    fs,
    io::{self, IsTerminal, Read, Write},
    net::Shutdown,
    os::unix::net::UnixStream,
    path::PathBuf,
    process::{Command, ExitCode, Stdio},
    time::{Duration, Instant},
};

const LABEL: &str = "dev.coble.daemon";
const USAGE: &str = "\
Usage: coble <command>

  up               Register the Docker socket and context, start the VM
  down             Stop every container and power the VM off
  status           State and memory use; never wakes the VM
  shell [cmd...]   Run a command (default: a shell) inside the VM
  logs             Print the VM's log
  uninstall        Remove the socket, login item and Docker context (keeps images and volumes)
  daemon           Run in the foreground instead of under launchd

Settings: ~/.coble/config.json";

fn main() -> ExitCode {
    let _ = log::set_logger(&Logger);
    let debug = std::env::var_os("COBLE_DEBUG").is_some();
    log::set_max_level(if debug {
        log::LevelFilter::Debug
    } else {
        log::LevelFilter::Info
    });

    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("up") => up(),
        Some("down") => down(),
        Some("status") => status(),
        Some("shell") => match shell(&args[1..]) {
            Ok(status) => return status,
            Err(e) => Err(e),
        },
        Some("logs") => logs(),
        Some("uninstall") => uninstall(),
        Some("daemon") => daemon::run(),
        Some("version" | "--version" | "-V") => {
            println!("coble {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Some("help" | "--help" | "-h") | None => {
            println!("{USAGE}");
            Ok(())
        }
        Some(other) => Err(anyhow::anyhow!("unknown command {other:?}\n\n{USAGE}")),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("coble: {e:#}");
            ExitCode::FAILURE
        }
    }
}

struct Logger;
impl log::Log for Logger {
    fn enabled(&self, m: &log::Metadata) -> bool {
        m.level() <= log::Level::Warn || m.target().starts_with("coble")
    }
    fn log(&self, r: &log::Record) {
        // libkrun hands over the guest's console as log records with this target.
        if r.target() == "init_or_kernel" {
            eprintln!("vm: {}", r.args().to_string().trim_end());
        } else if self.enabled(r.metadata()) {
            eprintln!("{} {}: {}", r.level(), r.target(), r.args());
        }
    }
    fn flush(&self) {}
}

// ---------------------------------------------------------------------------------------------
// launchd

fn plist_path() -> Result<PathBuf> {
    let home = std::env::var_os("HOME").context("HOME is not set")?;
    Ok(PathBuf::from(home).join(format!("Library/LaunchAgents/{LABEL}.plist")))
}

fn domain() -> String {
    // SAFETY: getuid has no failure mode.
    format!("gui/{}", unsafe { libc::getuid() })
}

fn up() -> Result<()> {
    let cfg = Config::load()?;
    cfg.guest_dir()?;
    let start = Instant::now();
    let xml = |s: &str| {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    };
    let exe = std::env::current_exe()?.canonicalize()?;
    // Interactive: launchd otherwise treats agents as background work and throttles their CPU
    // and disk, which would slow every container.
    // MallocLargeCache: macOS's allocator otherwise keeps large buffers that the engine has freed,
    // 40 to 90 MB after some work. It reads this only when a program starts.
    let plist = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>Label</key><string>{LABEL}</string>
  <key>ProgramArguments</key><array><string>{exe}</string><string>daemon</string></array>
  <key>EnvironmentVariables</key><dict>
    <key>COBLE_HOME</key><string>{home}</string>
    <key>MallocLargeCache</key><string>0</string>
  </dict>
  <key>Sockets</key><dict><key>docker</key><dict>
    <key>SockPathName</key><string>{home}/docker.sock</string>
    <key>SockPathMode</key><integer>384</integer>
  </dict></dict>
  <key>ProcessType</key><string>Interactive</string>
  <key>ThrottleInterval</key><integer>1</integer>
  <key>ExitTimeOut</key><integer>30</integer>
  <key>StandardErrorPath</key><string>{home}/daemon.log</string>
</dict></plist>
"#,
        exe = xml(&exe.to_string_lossy()),
        home = xml(&cfg.home.to_string_lossy()),
    );
    let path = plist_path()?;
    let loaded = launchctl(&["print", &format!("{}/{LABEL}", domain())]).is_ok();
    if !loaded || fs::read_to_string(&path).unwrap_or_default() != plist {
        if loaded {
            down()?; // let containers stop cleanly before launchd replaces the job
            launchctl(&["bootout", &format!("{}/{LABEL}", domain())])?;
        }
        fs::create_dir_all(path.parent().context("no LaunchAgents folder")?)?;
        fs::write(&path, &plist)?;
        launchctl(&["bootstrap", &domain(), &path.to_string_lossy()])?;
    }

    let socket = cfg.path("docker.sock");
    let docker = |args: &[&str]| {
        Command::new("docker")
            .args(args)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
    };
    match docker(&["context", "inspect", "coble"]) {
        Ok(s) if s.success() => {}
        Ok(_) => {
            let host = format!("host=unix://{}", socket.display());
            docker(&[
                "context",
                "create",
                "coble",
                "--description",
                "Coble",
                "--docker",
                &host,
            ])?;
        }
        Err(_) => eprintln!("The docker CLI is not installed: brew install docker docker-compose"),
    }

    let mut s = loop {
        match UnixStream::connect(&socket) {
            Ok(s) => break s,
            // launchd makes the socket a moment after `bootstrap` returns.
            Err(_) if start.elapsed() < Duration::from_secs(5) => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(e) => return Err(e).with_context(|| format!("connecting to {}", socket.display())),
        }
    };
    s.set_read_timeout(Some(Duration::from_secs(60)))?;
    s.write_all(b"GET /_ping HTTP/1.0\r\nHost: coble\r\n\r\n")?;
    let mut reply = String::new();
    s.read_to_string(&mut reply)?;
    if !reply.ends_with("OK") {
        bail!(
            "the engine did not start; see `coble logs` and {}",
            cfg.path("daemon.log").display()
        );
    }
    println!(
        "Ready in {:.2}s. Use it with: docker context use coble",
        start.elapsed().as_secs_f32()
    );
    Ok(())
}

fn down() -> Result<()> {
    let cfg = Config::load()?;
    let Ok(mut s) = UnixStream::connect(cfg.path("ctl.sock")) else {
        return Ok(()); // already asleep
    };
    s.write_all(b"poweroff\n")?;
    let _ = s.read(&mut [0u8]); // returns when the VM process is gone
    Ok(())
}

fn uninstall() -> Result<()> {
    let cfg = Config::load()?;
    down()?;
    let _ = launchctl(&["bootout", &format!("{}/{LABEL}", domain())]);
    let _ = fs::remove_file(plist_path()?);
    let _ = Command::new("docker")
        .args(["context", "rm", "-f", "coble"])
        .stderr(Stdio::null())
        .stdout(Stdio::null())
        .status();
    println!(
        "Removed. Images and volumes are still in {}",
        cfg.path("data.img").display()
    );
    Ok(())
}

fn launchctl(args: &[&str]) -> Result<()> {
    let out = Command::new("launchctl").args(args).output()?;
    if !out.status.success() {
        bail!(
            "launchctl {}: {}",
            args[0],
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Inspecting and entering the VM

fn status() -> Result<()> {
    match status::query(&Config::load()?.home)? {
        None => println!("asleep    0 MB"),
        Some(s) => println!(
            "running   {} MB   {} container(s)   pid {}",
            s.bytes >> 20,
            s.containers,
            s.pid
        ),
    }
    Ok(())
}

fn logs() -> Result<()> {
    let path = Config::load()?.path("daemon.log");
    let mut log = fs::File::open(&path).with_context(|| format!("opening {}", path.display()))?;
    io::copy(&mut log, &mut io::stdout())?;
    Ok(())
}

/// Runs a command in the VM and returns its exit status, see the agent's `PORT_CTL`.
fn shell(args: &[String]) -> Result<ExitCode> {
    let cfg = Config::load()?;
    let login = ["sh".to_string(), "-l".to_string()];
    let argv = if args.is_empty() { &login[..] } else { args };
    let mut vm =
        UnixStream::connect(cfg.path("ctl.sock")).context("the VM is asleep, run `coble up`")?;
    let terminal = io::stdin().is_terminal() && io::stdout().is_terminal();
    let (rows, cols) = if terminal { window_size() } else { (0, 0) };
    let mut request = format!("exec {rows} {cols} {}\n", argv.len()).into_bytes();
    for arg in argv {
        request.extend(arg.as_bytes());
        request.push(0);
    }
    vm.write_all(&request)?;

    let _raw = terminal.then(RawMode::enter);
    let mut to_vm = vm.try_clone()?;
    std::thread::spawn(move || {
        let _ = io::copy(&mut io::stdin().lock(), &mut to_vm);
        // The end of the input must not hang up a terminal.
        if !terminal {
            let _ = to_vm.shutdown(Shutdown::Write);
        }
    });
    let mut out = io::stdout().lock();
    let (mut buf, mut text) = ([0u8; 64 << 10], Vec::new());
    let mut nuls = 0;
    loop {
        let n = vm.read(&mut buf)?;
        if n == 0 {
            bail!("the VM ended the connection");
        }
        text.clear();
        let mut status = None;
        for &b in &buf[..n] {
            match (nuls, b) {
                (0, 0) => nuls = 1,
                (0, b) => text.push(b),
                (1, 0) => {
                    text.push(0);
                    nuls = 0;
                }
                (1, _) => nuls = 2,
                (_, code) => status = Some(ExitCode::from(code)),
            }
        }
        out.write_all(&text)?;
        out.flush()?;
        if let Some(status) = status {
            return Ok(status);
        }
    }
}

fn window_size() -> (u16, u16) {
    // SAFETY: TIOCGWINSZ fills in a winsize; if it fails, that stays zeroed.
    let size = unsafe {
        let mut size: libc::winsize = std::mem::zeroed();
        libc::ioctl(1, libc::TIOCGWINSZ, &mut size);
        size
    };
    match size.ws_row {
        0 => (24, 80),
        rows => (rows, size.ws_col),
    }
}

/// Puts the terminal in raw mode until dropped.
struct RawMode(Option<libc::termios>);
impl RawMode {
    fn enter() -> Self {
        // SAFETY: termios is plain data and fd 0 is a terminal.
        unsafe {
            let mut saved: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(0, &mut saved) != 0 {
                return Self(None);
            }
            let mut raw = saved;
            libc::cfmakeraw(&mut raw);
            libc::tcsetattr(0, libc::TCSANOW, &raw);
            Self(Some(saved))
        }
    }
}
impl Drop for RawMode {
    fn drop(&mut self) {
        if let Some(saved) = &self.0 {
            // SAFETY: restoring the settings read in `enter`.
            unsafe { libc::tcsetattr(0, libc::TCSANOW, saved) };
        }
    }
}
