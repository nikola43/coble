// Changed for Coble: see patches/krun-devices.patch.

//! Folders whose changes the embedder follows, for example with FSEvents, and passes on to the
//! guest. The guest may then keep what it learned below them for much longer.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{CStr, OsStr};
use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{RwLock, Weak};
use std::time::Duration;

use super::passthrough::{InodeAltKey, Inodes};

/// Cache time below a watched folder. It bounds how long a change nobody reported goes unnoticed.
pub(super) const LONG: Duration = Duration::from_secs(60);

static ROOTS: RwLock<BTreeMap<(i32, u64), PathBuf>> = RwLock::new(BTreeMap::new());
static SHARES: RwLock<Vec<Weak<Inodes>>> = RwLock::new(Vec::new());
static CHANGES: AtomicU64 = AtomicU64::new(0);

/// Replaces the watched folders, given as (device, inode) and real path. Start watching a folder
/// before adding it here. After removing one, make the guest drop its caches: they may still be
/// long-lived.
pub fn set_roots(roots: BTreeMap<(i32, u64), PathBuf>) {
    let current: BTreeSet<_> = roots.keys().copied().collect();
    // Whoever has locked a table of inodes may ask for the roots, so this must not hold both.
    let before = std::mem::replace(&mut *ROOTS.write().unwrap(), roots);
    let removed = !before.keys().all(|root| current.contains(root));
    for inodes in SHARES.read().unwrap().iter().filter_map(Weak::upgrade) {
        for data in inodes.write().unwrap().values() {
            if current.contains(&(data.dev, data.ino)) {
                data.watched.store(true, Ordering::Relaxed);
            } else if removed {
                // Lookups from a remaining root set it again on their way down.
                data.watched.store(false, Ordering::Relaxed);
            }
        }
    }
}

/// Whether the guest may have cached something in this folder, or watches it. Counts as noticing a
/// change, so call it for every change before passing it on.
pub fn changed_in(dev: i32, ino: u64) -> bool {
    CHANGES.fetch_add(1, Ordering::AcqRel);
    // One that was deleted and made again is mounted before the guest has looked at it.
    if is_root(dev, ino) {
        return true;
    }
    let key = InodeAltKey { ino, dev };
    let shares = SHARES.read().unwrap();
    let mut shares = shares.iter().filter_map(Weak::upgrade);
    shares.any(|inodes| inodes.read().unwrap().get_alt(&key).is_some())
}

pub(super) fn changes() -> u64 {
    CHANGES.load(Ordering::Acquire)
}

pub(super) fn is_root(dev: i32, ino: u64) -> bool {
    ROOTS.read().unwrap().contains_key(&(dev, ino))
}

/// Whether an open folder is below a root. A container can enter its working directory before that
/// is watched, and nobody looks the directory up again as long as something runs in it.
pub(super) fn is_below_root(dev: i32, folder: &File) -> bool {
    let roots = ROOTS.read().unwrap();
    let mut roots = roots.iter().filter(|((d, _), _)| *d == dev).peekable();
    if roots.peek().is_none() {
        return false;
    }
    let mut path = [0u8; libc::PATH_MAX as usize];
    // Safe because the call writes at most PATH_MAX bytes, and the buffer lives longer.
    let res = unsafe { libc::fcntl(folder.as_raw_fd(), libc::F_GETPATH, path.as_mut_ptr()) };
    let Ok(path) = CStr::from_bytes_until_nul(&path) else {
        return false;
    };
    let path = Path::new(OsStr::from_bytes(path.to_bytes()));
    res == 0 && roots.any(|(_, root)| path.starts_with(root))
}

/// Where a file is now. macOS answers this also for what others must not open, as in the trash.
pub(super) fn path_of(number: &CStr) -> io::Result<PathBuf> {
    let mut wanted = libc::attrlist {
        bitmapcount: libc::ATTR_BIT_MAP_COUNT,
        reserved: 0,
        commonattr: libc::ATTR_CMN_FULLPATH,
        volattr: 0,
        dirattr: 0,
        fileattr: 0,
        forkattr: 0,
    };
    // The size of it all, where the path is, its length, the path.
    let mut answer = [0u8; 12 + libc::PATH_MAX as usize];
    // Safe because the call writes at most that many bytes, and all of these live longer.
    let res = unsafe {
        libc::getattrlist(
            number.as_ptr(),
            (&raw mut wanted).cast(),
            answer.as_mut_ptr().cast(),
            answer.len(),
            0,
        )
    };
    if res < 0 {
        return Err(io::Error::last_os_error());
    }
    let path = CStr::from_bytes_until_nul(&answer[12..]).map_err(io::Error::other)?;
    Ok(Path::new(OsStr::from_bytes(path.to_bytes())).into())
}

pub(super) fn add_share(inodes: Weak<Inodes>) {
    SHARES.write().unwrap().push(inodes);
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::MetadataExt;
    use std::sync::Mutex;

    /// All tests share `ROOTS`, so only one that changes them may run at a time.
    pub static CHANGES_ROOTS: Mutex<()> = Mutex::new(());

    #[test]
    fn knows_folders_below_a_root_by_their_path() {
        let _alone = CHANGES_ROOTS.lock().unwrap();
        let parent = std::env::temp_dir().join(format!("krun-roots-{}", std::process::id()));
        fs::create_dir_all(parent.join("root/a/b")).unwrap();
        fs::create_dir_all(parent.join("root2")).unwrap();
        let root = fs::canonicalize(parent.join("root")).unwrap();
        let st = fs::metadata(&root).unwrap();
        let dev = st.dev() as i32;
        let below = |name: &str| is_below_root(dev, &File::open(parent.join(name)).unwrap());

        assert!(!below("root/a"));
        set_roots(BTreeMap::from([((dev, st.ino()), root)]));
        assert!(below("root") && below("root/a") && below("root/a/b"));
        assert!(!below("root2") && !below(""));
        assert!(!is_below_root(
            dev + 1,
            &File::open(parent.join("root/a")).unwrap()
        ));
        set_roots(BTreeMap::new());
        fs::remove_dir_all(&parent).unwrap();
    }
}
