// Changed for Coble: see patches/krun-devices.patch.

mod device;
mod event_handler;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(test)]
mod test_util;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "linux")]
use self::linux::FreePageReclaim;
#[cfg(target_os = "macos")]
use self::macos::FreePageReclaim;
#[cfg(target_os = "windows")]
use self::windows::FreePageReclaim;

pub use self::defs::uapi::VIRTIO_ID_BALLOON as TYPE_BALLOON;
pub use self::device::Balloon;

/// Guest RAM is mapped in blocks of this size, and only whole blocks go back to the host. libkrun has
/// 2 MiB. Smaller blocks cost time at the start (4 ms with 2 MiB, 15 with 512 KiB, 38 with 256 KiB
/// for 8 GiB), larger ones keep more free memory that lies between pages in use. The guest has to
/// report pieces of this size: page_reporting.page_reporting_order=7.
#[cfg(target_os = "macos")]
pub const RECLAIM_BLOCK_SIZE: u64 = 512 << 10;

mod defs {
    use super::super::QueueConfig;

    pub const BALLOON_DEV_ID: &str = "virtio_balloon";
    pub const NUM_QUEUES: usize = 5;
    pub const QUEUE_SIZE: u16 = 256;
    pub static QUEUE_CONFIG: [QueueConfig; NUM_QUEUES] = [QueueConfig::new(QUEUE_SIZE); NUM_QUEUES];

    pub mod uapi {
        pub const VIRTIO_F_VERSION_1: u32 = 32;
        pub const VIRTIO_ID_BALLOON: u32 = 5;
        pub const VIRTIO_BALLOON_F_STATS_VQ: u32 = 1;
        pub const VIRTIO_BALLOON_F_FREE_PAGE_HINT: u32 = 3;
        pub const VIRTIO_BALLOON_F_REPORTING: u32 = 5;
    }
}

/// How the balloon gives the pages of free page reports back to the host.
#[cfg_attr(feature = "ffi", ffier::export)]
#[repr(u32)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FreePageReportingMode {
    /// madvise() the reported pages on Linux and macOS, and DiscardVirtualMemory() them on
    /// Windows. On macOS, this doesn't release the pages that the guest has written to.
    #[default]
    Default = 0,
    /// On macOS, have the VMM replace the reported pages with fresh memory, which releases them
    /// even if the guest has written to them, at the cost of a few system calls per report. For
    /// this, the VMM maps guest RAM in blocks, and replaces whole blocks only.
    /// Other platforms don't implement this, and use [`FreePageReportingMode::Default`].
    Replace = 1,
}

#[derive(Debug)]
pub enum BalloonError {
    /// Failed to create event fd.
    EventFd(std::io::Error),
    /// Failed to start the thread that reclaims reported pages.
    #[cfg(target_os = "macos")]
    ReclaimThread(std::io::Error),
}

type Result<T> = std::result::Result<T, BalloonError>;
