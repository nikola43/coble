//! Browsing files inside a container or a volume, through the engine's control socket.

use crate::engine::Engine;
use serde::Serialize;
use std::{
    io,
    path::{Path, PathBuf},
};
use tauri::State;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::UnixStream,
};

const PREVIEW: usize = 256 << 10;

#[derive(Serialize, Debug, PartialEq)]
pub struct Entry {
    kind: char,
    mode: u32,
    size: u64,
    modified: i64,
    name: String,
}

#[derive(Serialize)]
pub struct Preview {
    /// `None` when it is not text.
    text: Option<String>,
    cut: bool,
}

/// `<verb>\n<root>\n<path>\n`, answered by `ok\n` and data or by `error: <text>\n`.
async fn ask(
    engine: &Engine,
    verb: &str,
    root: &str,
    path: &str,
) -> Result<BufReader<UnixStream>, String> {
    // Lines are the protocol, so a name that contains one could smuggle in a second request.
    if [root, path].iter().any(|s| s.chars().any(char::is_control)) {
        return Err("This name contains control characters, which Coble does not open".into());
    }
    if path.split('/').any(|part| part == "..") {
        return Err("Paths cannot contain ..".into());
    }
    let start = async || -> io::Result<_> {
        let mut s = UnixStream::connect(engine.home.join("ctl.sock")).await?;
        s.write_all(format!("{verb}\n{root}\n{path}\n").as_bytes())
            .await?;
        let mut s = BufReader::new(s);
        let mut answer = String::new();
        s.read_line(&mut answer).await?;
        Ok((s, answer))
    };
    let (s, answer) = start().await.map_err(|_| "asleep".to_string())?;
    match answer.trim_end() {
        "ok" => Ok(s),
        other => {
            let text = other.strip_prefix("error: ").unwrap_or(other);
            let text = if text.is_empty() {
                "The engine did not answer"
            } else {
                text
            };
            Err(text.into())
        }
    }
}

#[tauri::command]
pub async fn files(
    engine: State<'_, Engine>,
    root: String,
    path: String,
) -> Result<Vec<Entry>, String> {
    let mut reply = Vec::new();
    let mut s = ask(&engine, "ls", &root, &path).await?;
    s.read_to_end(&mut reply).await.map_err(|e| e.to_string())?;
    let mut list: Vec<Entry> = String::from_utf8_lossy(&reply)
        .lines()
        .filter_map(parse)
        .collect();
    list.sort_by(|a, b| {
        let key = |e: &Entry| (e.kind != 'd', e.name.to_lowercase());
        key(a).cmp(&key(b))
    });
    Ok(list)
}

/// `<d|f|l|o> <octal mode> <size> <mtime> <name>`; the name may contain spaces.
fn parse(line: &str) -> Option<Entry> {
    let mut f = line.splitn(5, ' ');
    Some(Entry {
        kind: f.next()?.chars().next()?,
        mode: u32::from_str_radix(f.next()?, 8).ok()?,
        size: f.next()?.parse().ok()?,
        modified: f.next()?.parse().ok()?,
        name: f.next()?.to_string(),
    })
}

#[tauri::command]
pub async fn preview(
    engine: State<'_, Engine>,
    root: String,
    path: String,
) -> Result<Preview, String> {
    let s = ask(&engine, "cat", &root, &path).await?;
    let mut data = Vec::new();
    let read = s.take(PREVIEW as u64 + 1).read_to_end(&mut data).await;
    read.map_err(|e| e.to_string())?;
    let cut = data.len() > PREVIEW;
    data.truncate(PREVIEW);
    let text = (!data.contains(&0)).then(|| String::from_utf8_lossy(&data).into_owned());
    Ok(Preview { text, cut })
}

/// Copies a file to Downloads and shows it in Finder.
#[tauri::command]
pub async fn save(engine: State<'_, Engine>, root: String, path: String) -> Result<(), String> {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let saved = copy_out(&engine, &root, &path, &home.join("Downloads")).await?;
    crate::host::reveal(saved.to_string_lossy().into_owned())
}

/// Finds a free name and never overwrites anything.
async fn copy_out(
    engine: &Engine,
    root: &str,
    path: &str,
    folder: &Path,
) -> Result<PathBuf, String> {
    let mut s = ask(engine, "cat", root, path).await?;
    let name = path.rsplit('/').next().unwrap_or_default();
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem, format!(".{ext}")),
        _ => (name, String::new()),
    };
    if stem.is_empty() {
        return Err("This is not a file".into());
    }
    for n in 1..1000 {
        let name = match n {
            1 => name.to_string(),
            n => format!("{stem} {n}{ext}"),
        };
        let target = folder.join(name);
        let mut file = match tokio::fs::File::create_new(&target).await {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("{}: {e}", target.display())),
        };
        let copied = match tokio::io::copy(&mut s, &mut file).await {
            Ok(_) => file.flush().await,
            Err(e) => Err(e),
        };
        if let Err(e) = copied {
            // Half a file would look like a whole one.
            let _ = tokio::fs::remove_file(&target).await;
            return Err(e.to_string());
        }
        return Ok(target);
    }
    Err("There are already too many files with this name".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listings_keep_odd_names() {
        let e = parse("f 100644 12 1798012064 a file  with spaces ").unwrap();
        assert_eq!((e.kind, e.mode, e.size), ('f', 0o100644, 12));
        assert_eq!(e.name, "a file  with spaces ");
        assert_eq!(parse("nonsense"), None);
    }

    #[tokio::test]
    async fn paths_cannot_smuggle_requests() {
        let engine = Engine::for_test("/nonexistent".into());
        for path in ["/a\npoweroff", "/a\r", "/../../etc"] {
            let e = ask(&engine, "ls", "/root", path).await.err().unwrap();
            assert!(e.contains("control") || e.contains(".."), "{e}");
        }
        assert_eq!(
            ask(&engine, "ls", "/root", "/ok").await.err().unwrap(),
            "asleep"
        );
    }

    #[tokio::test]
    async fn saving_never_overwrites() {
        let dir = std::env::temp_dir().join(format!("coble-save-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let guest = tokio::net::UnixListener::bind(dir.join("ctl.sock")).unwrap();
        tokio::spawn(async move {
            loop {
                let (mut s, _) = guest.accept().await.unwrap();
                let _ = s.read(&mut [0; 64]).await;
                s.write_all(b"ok\nfrom the container").await.unwrap();
            }
        });
        let engine = Engine::for_test(dir.clone());
        std::fs::write(dir.join("notes.txt"), "from the Mac").unwrap();
        for (path, name) in [
            ("/srv/notes.txt", "notes 2.txt"),
            ("/srv/notes.txt", "notes 3.txt"),
            ("/.env", ".env"),
        ] {
            let saved = copy_out(&engine, "/root", path, &dir).await.unwrap();
            assert_eq!(saved, dir.join(name));
            let text = std::fs::read_to_string(saved).unwrap();
            assert_eq!(text, "from the container");
        }
        let mine = std::fs::read_to_string(dir.join("notes.txt")).unwrap();
        assert_eq!(mine, "from the Mac");
        assert!(copy_out(&engine, "/root", "/srv/", &dir).await.is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
