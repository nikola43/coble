//! NAT networking through Apple's vmnet.framework, without root: on macOS 26+ the
//! `com.apple.security.virtualization` entitlement is enough, even with an ad-hoc signature.
//!
//! libkrun's virtio-net speaks one Ethernet frame per datagram, vmnet speaks batches of frames.
//! Both carry a virtio-net header, so checksums and segmentation stay offloaded end to end and a
//! "frame" is usually 64 KiB.

use anyhow::{Context, Result, bail, ensure};
use block2::{Block, RcBlock};
use std::{
    ffi::{CString, c_char, c_int, c_void},
    io,
    os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
    ptr,
    sync::{Mutex, mpsc},
    thread,
    time::Duration,
};

/// Largest datagram: a 64 KiB segment, its Ethernet header and the 12-byte virtio-net header.
const FRAME: usize = 65562;
const BATCH: usize = 64;
const VMNET_SUCCESS: u32 = 1000;
const VMNET_SHARED_MODE: u64 = 1001;
const PACKETS_AVAILABLE: u32 = 1;

/// CSUM, GUEST_CSUM, GUEST_TSO4, GUEST_TSO6, HOST_TSO4, HOST_TSO6.
pub const FEATURES: u32 = 1 | 1 << 1 | 1 << 7 | 1 << 8 | 1 << 11 | 1 << 12;

type Xpc = *mut c_void;
type Queue = *mut c_void;
type Handler = Block<dyn Fn(u32, Xpc)>;

#[repr(C)]
struct Packet {
    size: usize,
    iov: *mut libc::iovec,
    iovcnt: u32,
    flags: u32,
}

#[link(name = "vmnet", kind = "framework")]
unsafe extern "C" {
    static vmnet_operation_mode_key: *const c_char;
    static vmnet_start_address_key: *const c_char;
    static vmnet_end_address_key: *const c_char;
    static vmnet_subnet_mask_key: *const c_char;
    static vmnet_enable_tso_key: *const c_char;
    static vmnet_enable_virtio_header_key: *const c_char;
    static vmnet_allocate_mac_address_key: *const c_char;
    fn vmnet_start_interface(desc: Xpc, queue: Queue, done: &Handler) -> *mut c_void;
    fn vmnet_interface_set_event_callback(i: *mut c_void, mask: u32, q: Queue, cb: &Handler)
    -> u32;
    fn vmnet_read(i: *mut c_void, packets: *mut Packet, count: *mut c_int) -> u32;
    fn vmnet_write(i: *mut c_void, packets: *mut Packet, count: *mut c_int) -> u32;
}

unsafe extern "C" {
    fn xpc_dictionary_create(keys: *const *const c_char, values: *const Xpc, count: usize) -> Xpc;
    fn xpc_dictionary_set_uint64(d: Xpc, key: *const c_char, value: u64);
    fn xpc_dictionary_set_bool(d: Xpc, key: *const c_char, value: bool);
    fn xpc_dictionary_set_string(d: Xpc, key: *const c_char, value: *const c_char);
    fn dispatch_queue_create(label: *const c_char, attr: *const c_void) -> Queue;
}

#[derive(Clone, Copy)]
struct Interface(*mut c_void);
// SAFETY: vmnet interfaces may be read and written from any thread; each direction has one user.
unsafe impl Send for Interface {}

/// Returns the VM's end of a NAT network on `<subnet>.0/24` (the Mac is `.1`) right away. macOS
/// takes a quarter of a second to create the network, so that happens while the guest boots;
/// frames sent before then wait in the socket.
pub fn start(subnet: [u8; 3]) -> Result<(OwnedFd, [u8; 6])> {
    let (guest, host) = datagram_pair()?;
    thread::Builder::new().name("net".into()).spawn(move || {
        if let Err(e) = attach(subnet, host) {
            log::error!("{e:#}");
            std::process::exit(1);
        }
    })?;
    // Locally administered, and stable so the Mac's ARP entry survives a restart.
    Ok((guest, [0x02, b'c', b'b', subnet[0], subnet[1], subnet[2]]))
}

fn attach([a, b, c]: [u8; 3], host: OwnedFd) -> Result<()> {
    let address = |last: u8| CString::new(format!("{a}.{b}.{c}.{last}")).expect("no NUL");
    let (first, last) = (address(1), address(254));

    // SAFETY: documented vmnet/XPC calls. The dictionary, queue and interface are never released:
    // they live exactly as long as this process.
    unsafe {
        let desc = xpc_dictionary_create(ptr::null(), ptr::null(), 0);
        xpc_dictionary_set_uint64(desc, vmnet_operation_mode_key, VMNET_SHARED_MODE);
        xpc_dictionary_set_string(desc, vmnet_start_address_key, first.as_ptr());
        xpc_dictionary_set_string(desc, vmnet_end_address_key, last.as_ptr());
        xpc_dictionary_set_string(desc, vmnet_subnet_mask_key, c"255.255.255.0".as_ptr());
        xpc_dictionary_set_bool(desc, vmnet_allocate_mac_address_key, false);
        xpc_dictionary_set_bool(desc, vmnet_enable_tso_key, true);
        xpc_dictionary_set_bool(desc, vmnet_enable_virtio_header_key, true);

        let queue = dispatch_queue_create(c"dev.coble.vmnet".as_ptr(), ptr::null());
        let (tx, rx) = mpsc::channel();
        let done = RcBlock::new(move |status: u32, _: Xpc| _ = tx.send(status));
        let iface = Interface(vmnet_start_interface(desc, queue, &done));
        let status = rx
            .recv_timeout(Duration::from_secs(10))
            .context("vmnet did not answer")?;
        if status != VMNET_SUCCESS || iface.0.is_null() {
            bail!(
                "vmnet refused {a}.{b}.{c}.0/24 (status {status}). Another network may use that \
                 range (set \"subnet\" in config.json), or the binary lost its entitlements \
                 (run `make build`)"
            );
        }

        let to_guest = Mutex::new(Frames::new());
        let out = host.as_raw_fd();
        let available = RcBlock::new(move |_: u32, _: Xpc| {
            to_guest.lock().unwrap().vmnet_to_guest(iface, out);
        });
        ensure!(
            vmnet_interface_set_event_callback(iface.0, PACKETS_AVAILABLE, queue, &available)
                == VMNET_SUCCESS,
            "vmnet event callback"
        );
        log::debug!("network ready");
        Frames::new().guest_to_vmnet(iface, host);
    }
    Ok(())
}

fn datagram_pair() -> io::Result<(OwnedFd, OwnedFd)> {
    let mut fds = [0; 2];
    // SAFETY: socketpair fills both descriptors on success, and nothing else owns them.
    let pair = unsafe {
        if libc::socketpair(libc::AF_UNIX, libc::SOCK_DGRAM, 0, fds.as_mut_ptr()) != 0 {
            return Err(io::Error::last_os_error());
        }
        (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1]))
    };
    for fd in fds {
        for (opt, size) in [
            (libc::SO_SNDBUF, FRAME as c_int),
            (libc::SO_RCVBUF, 4 << 20),
        ] {
            // SAFETY: a c_int option on a live socket.
            let r =
                unsafe { libc::setsockopt(fd, libc::SOL_SOCKET, opt, (&raw const size).cast(), 4) };
            if r != 0 {
                return Err(io::Error::last_os_error());
            }
        }
    }
    Ok(pair)
}

/// A reusable batch of frame buffers with the descriptors that point into it.
struct Frames {
    data: Vec<u8>,
    iovs: Vec<libc::iovec>,
    packets: Vec<Packet>,
}
// SAFETY: the raw pointers only point into this value's own heap allocations.
unsafe impl Send for Frames {}

impl Frames {
    fn new() -> Self {
        // Untouched pages of a zeroed allocation cost nothing, so idle networking stays small.
        let mut data = vec![0u8; BATCH * FRAME];
        let (frames, _) = data.as_chunks_mut::<FRAME>();
        let mut iovs: Vec<_> = frames
            .iter_mut()
            .map(|c| libc::iovec {
                iov_base: c.as_mut_ptr().cast(),
                iov_len: FRAME,
            })
            .collect();
        let packets = iovs
            .iter_mut()
            .map(|v| Packet {
                size: FRAME,
                iov: v,
                iovcnt: 1,
                flags: 0,
            })
            .collect();
        Self {
            data,
            iovs,
            packets,
        }
    }

    fn vmnet_to_guest(&mut self, iface: Interface, out: RawFd) {
        loop {
            for (p, v) in self.packets.iter_mut().zip(&mut self.iovs) {
                (p.size, p.flags, v.iov_len) = (FRAME, 0, FRAME);
            }
            let mut n = BATCH as c_int;
            // SAFETY: every descriptor points at a FRAME-sized buffer.
            let ok = unsafe { vmnet_read(iface.0, self.packets.as_mut_ptr(), &mut n) };
            if ok != VMNET_SUCCESS || n <= 0 {
                return;
            }
            for (i, p) in self.packets[..n as usize].iter().enumerate() {
                send(out, &self.data[i * FRAME..][..p.size.min(FRAME)]);
            }
        }
    }

    fn guest_to_vmnet(&mut self, iface: Interface, from: OwnedFd) {
        loop {
            let mut n = 0;
            while n < BATCH {
                let flags = if n == 0 { 0 } else { libc::MSG_DONTWAIT };
                let buf = &mut self.data[n * FRAME..][..FRAME];
                // SAFETY: buf is a live, exclusive FRAME-sized slice.
                let r =
                    unsafe { libc::recv(from.as_raw_fd(), buf.as_mut_ptr().cast(), FRAME, flags) };
                if r <= 0 {
                    break;
                }
                (self.packets[n].size, self.iovs[n].iov_len) = (r as usize, r as usize);
                n += 1;
            }
            if n == 0 {
                match io::Error::last_os_error().kind() {
                    io::ErrorKind::Interrupted => continue,
                    _ => return, // the VM is gone
                }
            }
            let mut count = n as c_int;
            // SAFETY: the first n descriptors were filled above. A short write drops frames, as a
            // full NIC queue would; TCP recovers.
            unsafe { vmnet_write(iface.0, self.packets.as_mut_ptr(), &mut count) };
        }
    }
}

/// macOS reports a full datagram queue as ENOBUFS instead of blocking. Waiting briefly is far
/// cheaper than the TCP retransmit a dropped 64 KiB frame would cause.
fn send(fd: RawFd, frame: &[u8]) {
    for _ in 0..200 {
        // SAFETY: sending from a live slice.
        let r = unsafe { libc::send(fd, frame.as_ptr().cast(), frame.len(), 0) };
        if r >= 0 || io::Error::last_os_error().raw_os_error() != Some(libc::ENOBUFS) {
            return;
        }
        thread::sleep(Duration::from_micros(20));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn largest_frame_crosses_the_socket_whole() {
        use std::os::fd::AsRawFd;
        let (a, b) = super::datagram_pair().unwrap();
        super::send(a.as_raw_fd(), &vec![7u8; super::FRAME]);
        let mut buf = vec![0u8; super::FRAME + 1];
        let n = unsafe { libc::recv(b.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len(), 0) };
        assert_eq!(n as usize, super::FRAME);
    }
}
