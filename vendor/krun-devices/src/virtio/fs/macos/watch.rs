// Changed for Coble: see patches/krun-devices.patch.

//! Folders whose changes the embedder follows, for example with FSEvents, and passes on to the
//! guest. The guest may then keep what it learned below them for much longer.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{RwLock, Weak};
use std::time::Duration;

use super::passthrough::{InodeAltKey, Inodes};

/// Cache time below a watched folder. It bounds how long a change nobody reported goes unnoticed.
pub(super) const LONG: Duration = Duration::from_secs(60);

static ROOTS: RwLock<BTreeSet<(i32, u64)>> = RwLock::new(BTreeSet::new());
static SHARES: RwLock<Vec<Weak<Inodes>>> = RwLock::new(Vec::new());
static CHANGES: AtomicU64 = AtomicU64::new(0);

/// Replaces the watched folders, given as (device, inode). Start watching a folder before adding
/// it here. After removing one, make the guest drop its caches: they may still be long-lived.
pub fn set_roots(roots: BTreeSet<(i32, u64)>) {
    let mut current = ROOTS.write().unwrap();
    let removed = !current.is_subset(&roots);
    *current = roots;
    for inodes in SHARES.read().unwrap().iter().filter_map(Weak::upgrade) {
        for data in inodes.read().unwrap().values() {
            if current.contains(&(data.dev, data.ino)) {
                data.watched.store(true, Ordering::Relaxed);
            } else if removed {
                // Lookups from a remaining root set it again on their way down.
                data.watched.store(false, Ordering::Relaxed);
            }
        }
    }
}

/// Whether the guest may have cached something in this folder. Counts as noticing a change, so
/// call it for every change before passing it on.
pub fn changed_in(dev: i32, ino: u64) -> bool {
    CHANGES.fetch_add(1, Ordering::AcqRel);
    let key = InodeAltKey { ino, dev };
    let shares = SHARES.read().unwrap();
    let mut shares = shares.iter().filter_map(Weak::upgrade);
    shares.any(|inodes| inodes.read().unwrap().get_alt(&key).is_some())
}

pub(super) fn changes() -> u64 {
    CHANGES.load(Ordering::Acquire)
}

pub(super) fn is_root(dev: i32, ino: u64) -> bool {
    ROOTS.read().unwrap().contains(&(dev, ino))
}

pub(super) fn add_share(inodes: Weak<Inodes>) {
    SHARES.write().unwrap().push(inodes);
}
