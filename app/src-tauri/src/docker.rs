//! The engine's HTTP API over a Unix socket.
//!
//! Requests are HTTP/1.0, so every reply is a bare body that ends when the engine hangs up. Small
//! JSON replies and endless streams are then read the same way, without an HTTP library.

use serde_json::Value;
use std::{io, path::Path};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::UnixStream,
};

pub struct Reply {
    pub status: u16,
    /// Output of a process without a terminal comes in frames that name their stream.
    pub framed: bool,
    pub body: BufReader<UnixStream>,
}

pub async fn request(
    socket: &Path,
    method: &str,
    path: &str,
    body: Option<&Value>,
) -> io::Result<Reply> {
    // Both end up in the request head, so nothing that could add a header may pass.
    let known = matches!(method, "GET" | "POST" | "PUT" | "DELETE");
    if !known || !path.starts_with('/') || !path.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "malformed request",
        ));
    }
    let body = body.map(Value::to_string).unwrap_or_default();
    // Asking for an upgrade makes the engine say whether `exec` output is framed.
    let upgrade = if path.starts_with("/exec/") && path.ends_with("/start") {
        "Connection: Upgrade\r\nUpgrade: tcp\r\n"
    } else {
        ""
    };
    let mut socket = UnixStream::connect(socket).await?;
    let head = format!(
        "{method} {path} HTTP/1.0\r\nHost: coble\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\n{upgrade}\r\n{body}",
        body.len()
    );
    socket.write_all(head.as_bytes()).await?;

    let mut reply = Reply {
        status: 0,
        framed: false,
        body: BufReader::new(socket),
    };
    let mut line = String::new();
    loop {
        line.clear();
        if reply.body.read_line(&mut line).await? == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        if reply.status == 0 {
            let code = line.split(' ').nth(1).and_then(|c| c.parse().ok());
            reply.status = code.ok_or(io::ErrorKind::InvalidData)?;
        }
        reply.framed |= line.contains("vnd.docker.multiplexed-stream");
        if line.trim_end().is_empty() {
            return Ok(reply);
        }
    }
}

impl Reply {
    /// The whole body, or the engine's own error message.
    pub async fn text(mut self) -> Result<String, String> {
        let mut body = Vec::new();
        let read = self.body.read_to_end(&mut body).await;
        read.map_err(|e| e.to_string())?;
        let body = String::from_utf8_lossy(&body).into_owned();
        if self.status < 400 {
            return Ok(body);
        }
        let message = serde_json::from_str::<Value>(&body)
            .ok()
            .and_then(|v| v["message"].as_str().map(String::from));
        Err(message.unwrap_or_else(|| format!("The engine answered with status {}", self.status)))
    }
}

/// Turns engine output into text without breaking a frame or a character that spans two reads.
#[derive(Default)]
pub struct Decoder {
    framed: bool,
    pending: Vec<u8>,
    text: [Vec<u8>; 2],
}

impl Decoder {
    pub fn new(framed: bool) -> Self {
        Self {
            framed,
            ..Self::default()
        }
    }

    /// Returns `(is_stderr, text)` runs.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<(bool, String)> {
        let mut out: Vec<(bool, String)> = Vec::new();
        if !self.framed {
            self.text[0].extend_from_slice(bytes);
            out.push((false, take_text(&mut self.text[0])));
        } else {
            self.pending.extend_from_slice(bytes);
            let mut at = 0;
            while let Some(head) = self.pending.get(at..at + 8) {
                let len = u32::from_be_bytes([head[4], head[5], head[6], head[7]]) as usize;
                let stderr = head[0] == 2;
                let Some(data) = self.pending.get(at + 8..at + 8 + len) else {
                    break;
                };
                let buf = &mut self.text[stderr as usize];
                buf.extend_from_slice(data);
                let text = take_text(buf);
                match out.last_mut() {
                    Some((kind, run)) if *kind == stderr => run.push_str(&text),
                    _ => out.push((stderr, text)),
                }
                at += 8 + len;
            }
            self.pending.drain(..at);
        }
        out.retain(|(_, text)| !text.is_empty());
        out
    }
}

fn take_text(buf: &mut Vec<u8>) -> String {
    // A character cut short by the end of the input is the one UTF-8 error without a length.
    let cut_short = |at: &usize| {
        matches!(str::from_utf8(&buf[*at..]),
            Err(e) if e.valid_up_to() == 0 && e.error_len().is_none())
    };
    let tail = buf.len().saturating_sub(3)..buf.len();
    let end = tail.into_iter().find(cut_short).unwrap_or(buf.len());
    let rest = buf.split_off(end);
    let text = String::from_utf8_lossy(buf).into_owned();
    *buf = rest;
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(kind: u8, data: &[u8]) -> Vec<u8> {
        let mut f = vec![kind, 0, 0, 0];
        f.extend((data.len() as u32).to_be_bytes());
        f.extend(data);
        f
    }

    #[test]
    fn output_survives_any_split() {
        let mut wire = frame(1, "maré \u{1F6A2}\n".as_bytes());
        wire.extend(frame(2, b"oops\n"));
        wire.extend(frame(1, b"end"));
        for step in 1..wire.len() {
            let mut d = Decoder::new(true);
            let (mut out, mut err) = (String::new(), String::new());
            for part in wire.chunks(step) {
                for (stderr, text) in d.push(part) {
                    if stderr { &mut err } else { &mut out }.push_str(&text);
                }
            }
            assert_eq!((&*out, &*err), ("maré \u{1F6A2}\nend", "oops\n"), "{step}");
        }
        let mut d = Decoder::new(false);
        let text: String = "à\u{1F6A2}é"
            .as_bytes()
            .chunks(1)
            .flat_map(|b| d.push(b))
            .map(|(_, t)| t)
            .collect();
        assert_eq!(text, "à\u{1F6A2}é");
        assert_eq!(Decoder::new(false).push(b"a\xffb")[0].1, "a\u{FFFD}b");
    }

    #[tokio::test]
    async fn requests_cannot_smuggle_headers() {
        for path in ["/x HTTP/1.1\r\nEvil: 1", "/a b", "x", "/\u{e9}"] {
            let r = request(Path::new("/nonexistent"), "GET", path, None).await;
            let kind = r.err().map(|e| e.kind());
            assert_eq!(kind, Some(io::ErrorKind::InvalidInput), "{path:?}");
        }
    }
}
