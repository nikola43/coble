//! What the engine is doing, without waking it. Shared with the desktop app.

use std::{
    io::{self, Read, Write},
    os::{fd::AsRawFd, unix::net::UnixStream},
    path::Path,
    time::Duration,
};

pub struct Status {
    pub pid: i32,
    /// Memory as Activity Monitor counts it.
    pub bytes: u64,
    pub containers: u32,
}

/// `None` means asleep: no process, no memory.
pub fn query(home: &Path) -> io::Result<Option<Status>> {
    let Ok(mut s) = UnixStream::connect(home.join("ctl.sock")) else {
        return Ok(None);
    };
    s.set_read_timeout(Some(Duration::from_secs(5)))?;
    let pid = peer_pid(&s)?;
    s.write_all(b"containers\n")?;
    let mut n = String::new();
    s.read_to_string(&mut n)?;
    let containers = n.trim().parse().unwrap_or(0);
    Ok(Some(Status {
        pid,
        bytes: footprint(pid)?,
        containers,
    }))
}

fn peer_pid(s: &UnixStream) -> io::Result<i32> {
    let (mut pid, mut len) = (0i32, 4 as libc::socklen_t);
    // SAFETY: LOCAL_PEERPID writes one pid_t.
    let r = unsafe {
        let out = (&raw mut pid).cast();
        libc::getsockopt(
            s.as_raw_fd(),
            libc::SOL_LOCAL,
            libc::LOCAL_PEERPID,
            out,
            &mut len,
        )
    };
    if r == 0 {
        Ok(pid)
    } else {
        Err(io::Error::last_os_error())
    }
}

fn footprint(pid: i32) -> io::Result<u64> {
    // SAFETY: the flavor matches the struct passed.
    unsafe {
        let mut info: libc::rusage_info_v2 = std::mem::zeroed();
        match libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V2, (&raw mut info).cast()) {
            0 => Ok(info.ri_phys_footprint),
            _ => Err(io::Error::last_os_error()),
        }
    }
}
