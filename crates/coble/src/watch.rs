//! Hot reload and long caches. Follows changes on the Mac to the files and folders that running
//! containers have mounted, and tells the guest about each one: its kernel drops what it cached
//! for the file and wakes inotify watchers. Changes made by the guest itself are not reported.
//!
//! macOS reports late, so the guest doubts what it knows when a program starts. It sends a number
//! then, which goes as a mark into each stream, and gets it back once all of them reported it.

use crate::config::Config;
use krun_devices::virtio::fs::macos::watch::{changed_in, set_roots};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::{CStr, CString, OsStr, c_char, c_void},
    fs, io,
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
    ptr::null,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::UnixStream,
    sync::mpsc,
};

/// Batches of `<inotify mask> <path>\0`.
static QUEUE: OnceLock<mpsc::Sender<Vec<u8>>> = OnceLock::new();
static LOST: AtomicBool = AtomicBool::new(false);
/// No path: anything may have changed.
const EVERYTHING: &[u8] = b"0 \0";

/// What is mounted and watched.
static ROOTS: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// Tells the file server which folders it can rely on. It knows them by number, and a folder that
/// was deleted and made again has a new one.
fn number_roots(roots: &[PathBuf]) {
    let number = |p: &PathBuf| {
        let m = fs::metadata(p).ok().filter(fs::Metadata::is_dir)?;
        Some(((m.dev() as i32, m.ino()), p.clone()))
    };
    set_roots(roots.iter().filter_map(number).collect());
}

/// Every stream watches this folder as well. It has one file, whose name is the last mark.
static MARKS_DIR: OnceLock<PathBuf> = OnceLock::new();
static MARKS: Mutex<Marks> = Mutex::new(Marks {
    last: 0,
    doubt: None,
    reported: BTreeMap::new(),
});

struct Marks {
    last: u64,
    /// The guest's number for its doubt, and the first mark after that began.
    doubt: Option<(u64, u64)>,
    /// The last mark that each stream reported, by the stream's address.
    reported: BTreeMap<usize, u64>,
}

impl Marks {
    /// Makes the folder, with the first mark in it.
    fn start(dir: &Path) -> io::Result<()> {
        fs::create_dir_all(dir)?;
        for old in fs::read_dir(dir)? {
            fs::remove_file(old?.path())?;
        }
        fs::write(dir.join("0"), "")?;
        let _ = MARKS_DIR.set(fs::canonicalize(dir)?);
        Ok(())
    }

    fn doubt(&mut self, n: u64) {
        self.doubt = Some((n, self.last + 1));
        self.mark();
    }

    fn mark(&mut self) {
        let Some(dir) = MARKS_DIR.get() else { return };
        let last = dir.join(self.last.to_string());
        self.last += 1;
        let next = dir.join(self.last.to_string());
        // macOS merges some changes with the one before, but never these. If it fails, the guest
        // goes on asking until the next one.
        if let Err(e) = fs::rename(last, &next).or_else(|_| fs::write(&next, "")) {
            log::warn!("marking {}: {e}", next.display());
        }
    }

    /// Each stream passes on what it reported before this, so all of that is in the queue.
    fn reported(&mut self, stream: usize, mark: u64) {
        if let Some(last) = self.reported.get_mut(&stream) {
            *last = mark.max(*last);
        }
        if let Some((n, first)) = self.doubt
            && self.reported.values().all(|mark| *mark >= first)
        {
            queue(format!("0 {n}\0").into_bytes());
            self.doubt = None;
        }
    }
}

/// Passes changes on for as long as the process lives.
pub fn start(cfg: Arc<Config>) {
    let (tx, mut rx) = mpsc::channel(256);
    if QUEUE.set(tx).is_err() {
        return;
    }
    if let Err(e) = Marks::start(&cfg.path("marks")) {
        log::warn!("marks for changed files: {e}");
    }
    tokio::spawn(async move {
        loop {
            if let Err(e) = deliver(&cfg, &mut rx).await {
                log::warn!("telling the guest about changed files: {e}");
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    });
}

async fn deliver(cfg: &Config, rx: &mut mpsc::Receiver<Vec<u8>>) -> io::Result<()> {
    let guest = UnixStream::connect(cfg.path("ctl.sock")).await?;
    let (doubts, mut guest) = guest.into_split();
    let mut doubts = BufReader::new(doubts).lines();
    guest.write_all(b"changes\n").await?;
    LOST.store(true, Relaxed); // a broken earlier connection may have swallowed some
    loop {
        tokio::select! {
            Some(batch) = rx.recv() => {
                if LOST.swap(false, Relaxed) {
                    guest.write_all(EVERYTHING).await?;
                }
                guest.write_all(&batch).await?;
            }
            doubt = doubts.next_line() => match doubt?.map(|n| n.parse()) {
                Some(Ok(n)) => MARKS.lock().unwrap().doubt(n),
                _ => return Err(io::ErrorKind::UnexpectedEof.into()),
            },
        }
    }
}

fn queue(batch: Vec<u8>) {
    // A full queue means more batches follow, and the next one delivered makes up for this one.
    if QUEUE.get().is_some_and(|q| q.try_send(batch).is_err()) {
        LOST.store(true, Relaxed);
    }
}

/// A stream for each mounted file or folder. One for all of them would have to be replaced whenever
/// a container starts, and macOS loses the last few milliseconds of events then.
#[derive(Default)]
pub struct Watcher(BTreeMap<PathBuf, Stream>);

impl Watcher {
    /// Follows exactly these mounts from now on. Sources outside the shares, such as the engine's
    /// socket, are the guest's own files.
    pub fn set<'a>(&mut self, sources: impl Iterator<Item = &'a PathBuf>, shares: &[String]) {
        let shared = |p: &Path| shares.iter().any(|s| p.starts_with(s));
        // Changes that others make to a network drive are never reported.
        let local = |p: &Path| disk(p) & libc::MNT_LOCAL != 0;
        // A build may have deleted its folder just now, to make it again.
        let roots: BTreeSet<_> = sources
            .map(|p| fs::canonicalize(p).unwrap_or_else(|_| p.clone()))
            .filter(|p| {
                let new = || shared(p) && (p.is_dir() || p.is_file()) && local(p);
                self.0.contains_key(p) || new()
            })
            .collect();
        if self.0.keys().eq(&roots) {
            return;
        }
        for root in &roots {
            if !self.0.contains_key(root)
                && let Some(stream) = Stream::new(root)
            {
                self.0.insert(root.clone(), stream);
                let mut marks = MARKS.lock().unwrap();
                if marks.doubt.is_some() {
                    marks.mark(); // this stream began after the last one
                }
            }
        }
        // The file server relies on a stream only after it started, and no longer when it ends.
        let mut watched = ROOTS.lock().unwrap();
        *watched = self.0.keys().cloned().collect();
        watched.retain(|root| roots.contains(root));
        number_roots(&watched);
        drop(watched);
        let before = self.0.len();
        self.0.retain(|root, _| roots.contains(root));
        if self.0.len() < before {
            queue(EVERYTHING.to_vec());
        }
        log::debug!("watching {} mounts", self.0.len());
    }
}

/// The mount flags of the disk that has this file.
fn disk(path: &Path) -> i32 {
    let Ok(path) = CString::new(path.as_os_str().as_bytes()) else {
        return 0;
    };
    // SAFETY: statfs only writes to the struct, and an all-zero one is valid.
    unsafe {
        let mut st: libc::statfs = std::mem::zeroed();
        libc::statfs(path.as_ptr(), &mut st);
        st.f_flags as i32
    }
}

// ---------------------------------------------------------------------------------------------
// FSEvents

type Callback =
    extern "C" fn(*const c_void, *mut c_void, usize, *const *const c_char, *const u32, *const u64);

#[link(name = "CoreServices", kind = "framework")]
unsafe extern "C" {
    static kCFTypeArrayCallBacks: c_void;
    fn CFStringCreateWithFileSystemRepresentation(
        a: *const c_void,
        s: *const c_char,
    ) -> *const c_void;
    fn CFArrayCreate(
        a: *const c_void,
        v: *const *const c_void,
        n: isize,
        cb: *const c_void,
    ) -> *const c_void;
    fn CFRelease(o: *const c_void);
    fn FSEventStreamCreate(
        allocator: *const c_void,
        callback: Callback,
        context: *const c_void,
        paths: *const c_void,
        since: u64,
        latency: f64,
        flags: u32,
    ) -> *mut c_void;
    fn FSEventStreamSetDispatchQueue(stream: *mut c_void, queue: *mut c_void);
    fn FSEventStreamStart(stream: *mut c_void) -> u8;
    fn FSEventStreamStop(stream: *mut c_void);
    fn FSEventStreamInvalidate(stream: *mut c_void);
    fn FSEventStreamRelease(stream: *mut c_void);
    fn dispatch_get_global_queue(identifier: isize, flags: usize) -> *mut c_void;
}

struct Stream(*mut c_void);
// SAFETY: FSEvents streams may be used from any thread, one at a time.
unsafe impl Send for Stream {}

impl Stream {
    fn new(root: &Path) -> Option<Self> {
        const NO_DEFER: u32 = 0x2;
        const WATCH_ROOT: u32 = 0x4;
        const FILE_EVENTS: u32 = 0x10;
        const MARK_SELF: u32 = 0x20;
        const FLAGS: u32 = NO_DEFER | WATCH_ROOT | FILE_EVENTS | MARK_SELF;
        const SINCE_NOW: u64 = u64::MAX;
        // Only within one stream do reports arrive in the order in which things happened.
        let paths = [Some(root), MARKS_DIR.get().map(|dir| &**dir)];
        let paths = paths.into_iter().flatten();
        let paths: Result<Vec<_>, _> = paths
            .map(|p| CString::new(p.as_os_str().as_bytes()))
            .collect();
        let paths = paths.ok()?;
        // SAFETY: every CF object is released once, and the stream retains what it needs.
        unsafe {
            let cf = |p: &CString| CFStringCreateWithFileSystemRepresentation(null(), p.as_ptr());
            let cf: Vec<_> = paths.iter().map(cf).filter(|p| !p.is_null()).collect();
            let count = cf.len() as isize;
            let paths = CFArrayCreate(null(), cf.as_ptr(), count, &raw const kCFTypeArrayCallBacks);
            let stream =
                FSEventStreamCreate(null(), on_events, null(), paths, SINCE_NOW, 0.01, FLAGS);
            cf.into_iter().for_each(|p| CFRelease(p));
            CFRelease(paths);
            if stream.is_null() {
                return None;
            }
            let stream = Self(stream);
            MARKS.lock().unwrap().reported.insert(stream.0 as usize, 0);
            FSEventStreamSetDispatchQueue(stream.0, dispatch_get_global_queue(0, 0));
            (FSEventStreamStart(stream.0) != 0).then_some(stream)
        }
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        let address = self.0 as usize;
        MARKS.lock().unwrap().reported.remove(&address);
        // SAFETY: the stream was created and given a queue in `new`, and is not used after this.
        unsafe {
            FSEventStreamStop(self.0);
            FSEventStreamInvalidate(self.0);
            FSEventStreamRelease(self.0);
        }
    }
}

extern "C" fn on_events(
    stream: *const c_void,
    _: *mut c_void,
    count: usize,
    paths: *const *const c_char,
    flags: *const u32,
    _: *const u64,
) {
    // SAFETY: FSEvents passes `count` C strings and flags that live until this returns.
    let events = unsafe {
        let paths = std::slice::from_raw_parts(paths, count);
        let flags = std::slice::from_raw_parts(flags, count);
        paths.iter().map(|p| CStr::from_ptr(*p)).zip(flags)
    };
    const OWN: u32 = 0x8_0000;
    const FOLDER: u32 = 0x2_0000;
    const NEW_OR_GONE: u32 = 0x100 | 0x200 | 0x800;
    let mut batch = Vec::new();
    let mut parent = (PathBuf::new(), false);
    let mut mark = None;
    for (path, flags) in events {
        let path = Path::new(OsStr::from_bytes(path.to_bytes()));
        let mask = match inotify_mask(*flags) {
            Some(mask) => mask,
            // The guest looks at what is there now. If it is another file, it says so itself.
            None if path.is_file() => 0,
            None => {
                number_roots(&ROOTS.lock().unwrap());
                changed_in(0, 0);
                batch.extend(EVERYTHING);
                continue;
            }
        };
        let Some(dir) = path.parent() else { continue };
        // A mounted folder was deleted and made again. Only the first time counts as RootChanged.
        let mut root = false;
        if flags & FOLDER != 0 && flags & NEW_OR_GONE != 0 {
            let roots = ROOTS.lock().unwrap();
            root = roots.iter().any(|root| root == path);
            if root {
                number_roots(&roots);
            }
        }
        if flags & OWN != 0 {
            if MARKS_DIR.get().is_some_and(|marks| marks == dir) {
                let n = path.file_name().and_then(OsStr::to_str);
                mark = mark.max(n.and_then(|n| n.parse().ok()));
            }
            continue;
        }
        if parent.0 != dir {
            let known = |m: fs::Metadata| changed_in(m.dev() as i32, m.ino());
            // On exFAT and FAT, the file server does not know files by number.
            let known = fs::symlink_metadata(dir).is_ok_and(known);
            // The folder of a mount comes first, as IN_DELETE: if it was made again, the mount has to
            // move on before anyone is told what is in it.
            let mounted = ROOTS.lock().unwrap().iter().any(|root| root == dir);
            if mounted {
                batch.extend(b"512 ");
                batch.extend(dir.as_os_str().as_bytes());
                batch.push(0);
            }
            let known = known || mounted || disk(dir) & libc::MNT_DOVOLFS == 0;
            parent = (dir.into(), known);
        }
        // The guest has cached nothing, and watches nothing, in folders it never looked at.
        if parent.1 || root {
            batch.extend(format!("{mask} ").as_bytes());
            batch.extend(path.as_os_str().as_bytes());
            batch.push(0);
        }
    }
    if !batch.is_empty() {
        queue(batch);
    }
    if let Some(mark) = mark {
        MARKS.lock().unwrap().reported(stream as usize, mark);
    }
}

/// None if events were lost, or if something else or nothing is at the path of a mount now.
fn inotify_mask(flags: u32) -> Option<u32> {
    // MustScanSubDirs, UserDropped, KernelDropped, EventIdsWrapped, RootChanged, Mount, Unmount
    if flags & 0xef != 0 {
        return None;
    }
    let when = |fsevents: u32, inotify: u32| if flags & fsevents != 0 { inotify } else { 0 };
    const CREATED: u32 = 0x100;
    const REMOVED: u32 = 0x200;
    const RENAMED: u32 = 0x800;
    const MODIFIED: u32 = 0x1000;
    const CLONED: u32 = 0x40_0000;
    const METADATA: u32 = 0x400 | 0x2000 | 0x4000 | 0x8000; // inode, Finder info, owner, xattr
    // Flags of quick successive changes arrive merged, so the guest checks what is there now.
    Some(
        when(CREATED | RENAMED | CLONED, 0x100) // IN_CREATE
            | when(REMOVED | RENAMED, 0x200) // IN_DELETE
            | when(MODIFIED | CLONED, 0x2) // IN_MODIFY
            | when(METADATA, 0x4), // IN_ATTRIB
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_changes_below_a_root() {
        let dir = std::env::temp_dir().join(format!("coble-watch-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let (tx, mut rx) = mpsc::channel(16);
        QUEUE.set(tx).unwrap();
        // Not through `Watcher`: no guest knows this folder, so its events would be filtered out.
        assert_eq!(inotify_mask(0x1000 | 0x10000), Some(0x2));
        assert_eq!(inotify_mask(0x800 | 0x10000), Some(0x300));
        assert_eq!(inotify_mask(0x1), None);
        Marks::start(&dir.join("marks")).unwrap();
        let mut w = Watcher::default();
        let sources = [dir.clone(), dir.join("missing"), "/usr".into()];
        w.set(sources.iter(), &["/private/var/folders".into()]);
        assert_eq!(w.0.len(), 1);
        for n in [7, 8] {
            MARKS.lock().unwrap().doubt(n);
            let mut wait = (0..500).map(|_| std::thread::sleep(Duration::from_millis(10)));
            let done = wait.find_map(|()| rx.try_recv().ok());
            assert_eq!(done.unwrap(), format!("0 {n}\0").into_bytes());
        }
        w.set([].iter(), &[]);
        assert_eq!(rx.try_recv().unwrap(), EVERYTHING);
        fs::remove_dir_all(&dir).unwrap();
    }
}
