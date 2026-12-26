//! Things on the Mac itself: the buildx command, USB devices, opening links and folders.

use serde::Serialize;
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Stdio,
};
use tauri::State;
use tokio::process::Command;

use crate::engine::Engine;

/// Apps started from Finder get a bare PATH, without Homebrew.
pub fn path() -> String {
    let own = std::env::var("PATH").unwrap_or_default();
    format!("{own}:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin")
}

fn buildx() -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    [
        home.join(".docker/cli-plugins"),
        "/opt/homebrew/lib/docker/cli-plugins".into(),
        "/usr/local/lib/docker/cli-plugins".into(),
        "/opt/homebrew/bin".into(),
        "/usr/local/bin".into(),
        "/Applications/Docker.app/Contents/Resources/cli-plugins".into(),
    ]
    .into_iter()
    .map(|dir: PathBuf| dir.join("docker-buildx"))
    .find(|file| file.exists())
}

/// Which folder a build came from. Only the buildx that ran it knows, in one small file per build.
fn source(id: &str) -> Value {
    let config = std::env::var_os("BUILDX_CONFIG").map(PathBuf::from);
    let home = || PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let refs = config
        .unwrap_or_else(|| home().join(".docker/buildx"))
        .join("refs");
    let folders = |dir: PathBuf| fs::read_dir(dir).into_iter().flatten().flatten();
    folders(refs)
        .flat_map(|builder| folders(builder.path()))
        .find_map(|node| fs::read(node.path().join(id)).ok())
        .and_then(|state| serde_json::from_slice(&state).ok())
        .unwrap_or_default()
}

/// Build history, read with buildx because the engine only offers it over gRPC.
#[tauri::command]
pub async fn builds(engine: State<'_, Engine>, id: Option<String>) -> Result<Value, String> {
    let Some(buildx) = buildx() else {
        return Err("no-buildx".into());
    };
    let run = async |args: &[&str]| -> Result<String, String> {
        let out = Command::new(&buildx)
            .arg("history")
            .args(args)
            // Its own state folder and an explicit host: the person's Docker setup stays untouched.
            .env(
                "DOCKER_HOST",
                format!("unix://{}/vm.sock", engine.home.display()),
            )
            .env("DOCKER_CONFIG", engine.home.join("buildx"))
            .env("BUILDX_CONFIG", engine.home.join("buildx"))
            .env_remove("DOCKER_CONTEXT")
            .stdin(Stdio::null())
            .output()
            .await
            .map_err(|e| e.to_string())?;
        let (stdout, stderr) = (
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr),
        );
        match out.status.success() {
            // `logs` writes to the error stream. For the others that only has warnings.
            true if stdout.trim().is_empty() => Ok(stderr.into_owned()),
            true => Ok(stdout.into_owned()),
            false => Err(stderr.trim().trim_start_matches("ERROR: ").to_string()),
        }
    };
    match id {
        None => {
            let lines = run(&["ls", "--format", "{{json .}}"]).await?;
            let parse = |line: &str| {
                let mut build: Value = serde_json::from_str(line).ok()?;
                build["source"] = source(build["ref"].as_str()?.rsplit('/').next()?);
                Some(build)
            };
            Ok(Value::Array(lines.lines().filter_map(parse).collect()))
        }
        Some(id) if !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric()) => {
            let (inspect, logs) = (["inspect", &id, "--format", "json"], ["logs", &id]);
            let (detail, log) = tokio::join!(run(&inspect), run(&logs));
            let detail: Value = serde_json::from_str(&detail?).map_err(|e| e.to_string())?;
            Ok(serde_json::json!({ "detail": detail, "log": log.unwrap_or_else(|e| e) }))
        }
        Some(_) => Err("malformed build id".into()),
    }
}

#[derive(Serialize, Default, Debug, PartialEq)]
pub struct Usb {
    name: String,
    vendor: String,
    serial: String,
    vendor_id: u32,
    product_id: u32,
}

#[tauri::command]
pub async fn usb() -> Result<Vec<Usb>, String> {
    let out = Command::new("/usr/sbin/ioreg")
        .args(["-r", "-c", "IOUSBHostDevice", "-d", "1", "-w", "0"])
        .output()
        .await
        .map_err(|e| e.to_string())?;
    Ok(parse_ioreg(&String::from_utf8_lossy(&out.stdout)))
}

/// Entries start with `+-o Name@location`, properties look like `"key" = value`.
fn parse_ioreg(text: &str) -> Vec<Usb> {
    let mut list: Vec<Usb> = Vec::new();
    for line in text.lines() {
        if let Some((_, entry)) = line.split_once("+-o ") {
            let name = entry.split(['@', '<']).next().unwrap_or_default().trim();
            list.push(Usb {
                name: name.into(),
                ..Usb::default()
            });
            continue;
        }
        let (Some(device), Some((key, value))) = (list.last_mut(), line.split_once(" = ")) else {
            continue;
        };
        let value = value.trim().trim_matches('"');
        match key.trim_matches([' ', '|', '"']) {
            "USB Product Name" => device.name = value.into(),
            "USB Vendor Name" => device.vendor = value.into(),
            "USB Serial Number" => device.serial = value.into(),
            "idVendor" => device.vendor_id = value.parse().unwrap_or(0),
            "idProduct" => device.product_id = value.parse().unwrap_or(0),
            _ => {}
        }
    }
    list
}

fn open(args: &[&str]) -> Result<(), String> {
    let mut cmd = std::process::Command::new("/usr/bin/open");
    let mut child = cmd.args(args).spawn().map_err(|e| e.to_string())?;
    std::thread::spawn(move || child.wait()); // or it stays behind as a zombie
    Ok(())
}

/// Opens a published port in the browser. Takes a number, so no page content picks the address.
#[tauri::command]
pub fn open_port(engine: State<Engine>, port: u16, guest: bool) -> Result<(), String> {
    let host = if guest {
        engine.address()
    } else {
        "localhost".into()
    };
    let scheme = if port == 443 || port == 8443 {
        "https"
    } else {
        "http"
    };
    open(&[&format!("{scheme}://{host}:{port}")])
}

#[tauri::command]
pub fn reveal(path: String) -> Result<(), String> {
    if !path.starts_with('/') || !Path::new(&path).exists() {
        return Err("That folder is not on this Mac".into());
    }
    open(&["-R", &path])
}

pub fn open_log(engine: &Engine) -> Result<(), String> {
    let log = engine.home.join("daemon.log");
    if !log.exists() {
        return Err("The engine has not written a log yet".into());
    }
    open(&["-a", "Console", &log.to_string_lossy()])
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_usb_devices_from_ioreg() {
        let text = r#"+-o YubiKey OTP+FIDO+CCID@01100000  <class IOUSBHostDevice, id 0x1000>
    {
      "idProduct" = 1031
      "USB Product Name" = "YubiKey OTP+FIDO+CCID"
      "idVendor" = 4176
      "USB Vendor Name" = "Yubico"
    }

+-o Unnamed@02100000  <class IOUSBHostDevice, id 0x2000>
    {
      "USB Serial Number" = "A1 = B2"
    }
"#;
        let got = super::parse_ioreg(text);
        assert_eq!(got.len(), 2);
        assert_eq!((&*got[0].vendor, got[0].vendor_id), ("Yubico", 4176));
        assert_eq!((&*got[1].name, &*got[1].serial), ("Unnamed", "A1 = B2"));
    }
}
