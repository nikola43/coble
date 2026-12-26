// Changed for Coble: see patches/krun-devices.patch.

use crate::virtio::descriptor_utils::{Reader, Writer};

use super::super::DeviceQueue;
use super::device::{CacheType, DiskProperties};
use crate::virtio::DescriptorChain;

use crate::virtio::file_traits::FileReadWriteAtVolatile;
use crate::virtio::{InterruptTransport, Queue};
use crossbeam_channel::{Sender, unbounded};
use std::io::{self, Write};
use std::num::NonZeroUsize;
#[cfg(unix)]
use std::os::fd::AsRawFd;
use std::result;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use utils::epoll::{ControlOperation, Epoll, EpollEvent, EventSet};
use utils::eventfd::EventFd;
#[cfg(target_os = "windows")]
use utils::windows::AsRawFd;
use virtio_bindings::virtio_blk::*;
use vm_memory::{ByteValued, GuestAddress, GuestMemoryMmap};

#[allow(dead_code)]
#[derive(Debug)]
pub enum RequestError {
    Discarding(io::Error),
    DiscardingToZero(io::Error),
    FlushingToDisk(io::Error),
    InvalidDataLength,
    ReadingFromDescriptor(io::Error),
    WritingToDescriptor(io::Error),
    WritingZeroes(io::Error),
    UnknownRequest,
}

/// The request header represents the mandatory fields of each block device request.
///
/// A request header contains the following fields:
///   * request_type: an u32 value mapping to a read, write or flush operation.
///   * reserved: 32 bits are reserved for future extensions of the Virtio Spec.
///   * sector: an u64 value representing the offset where a read/write is to occur.
///
/// The header simplifies reading the request from memory as all request follow
/// the same memory layout.
#[derive(Copy, Clone, Default)]
#[repr(C)]
pub struct RequestHeader {
    request_type: u32,
    _reserved: u32,
    sector: u64,
}
// Safe because RequestHeader only contains plain data.
unsafe impl ByteValued for RequestHeader {}

#[derive(Copy, Clone, Default)]
#[repr(C)]
pub struct DiscardWriteData {
    sector: u64,
    num_sectors: u32,
    flags: u32,
}
// Safe because DiscardWriteData only contains plain data.
unsafe impl ByteValued for DiscardWriteData {}

/// A request with the addresses that it had when it came, since the guest can change its descriptors.
struct Job {
    head_index: u16,
    readable: Vec<(GuestAddress, u32)>,
    writable: Vec<(GuestAddress, u32)>,
}

impl Job {
    fn new(head: DescriptorChain) -> Self {
        let address = |desc: DescriptorChain| (desc.addr, desc.len);
        Self {
            head_index: head.index,
            readable: head.clone().into_iter().readable().map(address).collect(),
            writable: head.into_iter().writable().map(address).collect(),
        }
    }
}

/// What every thread needs that does requests.
struct Requests {
    queue: Mutex<Queue>,
    interrupt: InterruptTransport,
    mem: GuestMemoryMmap,
    disk: DiskProperties,
}

impl Requests {
    fn next(&self) -> Option<Job> {
        self.queue.lock().unwrap().pop(&self.mem).map(Job::new)
    }

    fn finish(&self, head_index: u16, len: u32) {
        let notify = {
            let mut queue = self.queue.lock().unwrap();
            if let Err(e) = queue.add_used(&self.mem, head_index, len) {
                error!("failed to add used elements to the queue: {e:?}");
            }
            queue.needs_notification(&self.mem).unwrap()
        };
        if notify && let Err(e) = self.interrupt.try_signal_used_queue() {
            error!("error signalling queue: {e:?}");
        }
    }

    /// Does a request here, or in the pool if there is one and it can take long.
    fn handle(&self, job: Job, pool: Option<&Sender<Job>>) {
        let head_index = job.head_index;
        let mut writer = match Writer::from_guest_buffers(&self.mem, job.writable.iter().copied()) {
            Ok(writer) => writer,
            Err(e) => {
                error!("invalid descriptor chain: {e:?}");
                return self.finish(head_index, 0);
            }
        };
        let Some(data_len) = writer.available_bytes().checked_sub(1) else {
            return self.finish(head_index, 0);
        };
        let mut status_writer = writer.split_at(data_len).unwrap();

        let result = match self.read_header(&job) {
            Ok((header, reader)) => {
                if let Some(pool) = pool
                    && takes_long(&header, &reader)
                {
                    // The threads of the pool outlive its sender.
                    return pool.send(job).unwrap();
                }
                BlockWorker::process_request(header, reader, &mut writer, &self.disk)
            }
            Err(e) => Err(e),
        };
        let (status, len) = match result {
            Ok(len) => (VIRTIO_BLK_S_OK, len),
            Err(e) => {
                error!("error processing request: {e:?}");
                (VIRTIO_BLK_S_IOERR, 0)
            }
        };
        let status_len = match status_writer.write_obj(status as u8) {
            Ok(()) => 1,
            Err(e) => {
                error!("Failed to write virtio block status: {e:?}");
                0
            }
        };
        self.finish(head_index, (len + status_len) as u32);
    }

    fn read_header(&self, job: &Job) -> result::Result<(RequestHeader, Reader<'_>), RequestError> {
        let mut reader = Reader::from_guest_buffers(&self.mem, job.readable.iter().copied())
            .map_err(|e| {
                error!("invalid descriptor chain: {e:?}");
                RequestError::InvalidDataLength
            })?;
        let header = reader
            .read_obj()
            .map_err(RequestError::ReadingFromDescriptor)?;
        Ok((header, reader))
    }
}

/// Whether a request is worth the way to another thread. A small write only goes to the host's page cache.
fn takes_long(header: &RequestHeader, data: &Reader) -> bool {
    match header.request_type {
        VIRTIO_BLK_T_OUT => data.available_bytes() >= DIRECT_WRITE_BYTES,
        VIRTIO_BLK_T_GET_ID => false,
        _ => true,
    }
}

/// From this size on, a write bypasses the host's page cache. The guest has the data in its own.
const DIRECT_WRITE_BYTES: usize = 64 * 1024;

/// macOS writes whole pages directly. If a write begins or ends elsewhere, all of it goes through the
/// page cache, and slower than usual. So the ends are written on their own.
const HOST_PAGE_BYTES: u64 = 16 * 1024;

fn write_data(mut data: Reader, disk: &DiskProperties, offset: u64) -> io::Result<usize> {
    let len = data.available_bytes();
    let end = offset
        .checked_add(len as u64)
        .filter(|end| *end <= disk.nsectors() * 512)
        .ok_or_else(|| io::Error::other("write past the end of the disk"))?;
    let start = offset.next_multiple_of(HOST_PAGE_BYTES);
    let stop = end - end % HOST_PAGE_BYTES;
    if let Some(direct) = disk.direct()
        && start + DIRECT_WRITE_BYTES as u64 <= stop
    {
        let mut pages = data
            .split_at((start - offset) as usize)
            .map_err(io::Error::other)?;
        let last = pages
            .split_at((stop - start) as usize)
            .map_err(io::Error::other)?;
        write_all(pages, direct, start)?;
        write_all(last, disk, stop)?;
    }
    write_all(data, disk, offset)?;
    Ok(len)
}

fn write_all(
    mut data: Reader,
    to: impl FileReadWriteAtVolatile + Copy,
    mut offset: u64,
) -> io::Result<()> {
    while data.available_bytes() > 0 {
        match data.read_to_at(to, data.available_bytes(), offset) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(n) => offset += n as u64,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Threads for the requests that take long. Dropping it waits until all of them are done.
struct Pool {
    jobs: Option<Sender<Job>>,
    workers: Vec<JoinHandle<()>>,
}

impl Pool {
    fn new(size: usize, requests: &Arc<Requests>) -> Self {
        let (jobs, rx) = unbounded::<Job>();
        let workers = (0..size)
            .map(|i| {
                let (rx, requests) = (rx.clone(), requests.clone());
                thread::Builder::new()
                    .name(format!("block worker {i}"))
                    .spawn(move || rx.iter().for_each(|job| requests.handle(job, None)))
                    .unwrap()
            })
            .collect();
        Self {
            jobs: Some(jobs),
            workers,
        }
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        self.jobs.take();
        for worker in self.workers.drain(..) {
            if let Err(e) = worker.join() {
                error!("error waiting for block worker thread: {e:?}");
            }
        }
    }
}

pub struct BlockWorker {
    event: Arc<EventFd>,
    requests: Arc<Requests>,
    stop_fd: EventFd,
    parallel_reads: bool,
    read_pool_size: Option<NonZeroUsize>,
}

impl BlockWorker {
    pub fn new(
        device_queue: DeviceQueue,
        interrupt: InterruptTransport,
        mem: GuestMemoryMmap,
        disk: DiskProperties,
        stop_fd: EventFd,
        parallel_reads: bool,
        read_pool_size: Option<NonZeroUsize>,
    ) -> Self {
        Self {
            event: device_queue.event,
            requests: Arc::new(Requests {
                queue: Mutex::new(device_queue.queue),
                interrupt,
                mem,
                disk,
            }),
            stop_fd,
            parallel_reads,
            read_pool_size,
        }
    }

    pub fn run(self) -> thread::JoinHandle<()> {
        thread::Builder::new()
            .name("block worker".into())
            .spawn(|| self.work())
            .unwrap()
    }

    fn work(self) {
        let virtq_ev_fd = self.event.as_raw_fd();
        let stop_ev_fd = self.stop_fd.as_raw_fd();
        let pool = self
            .parallel_reads
            .then(|| {
                resolve_read_pool_size(
                    self.read_pool_size,
                    thread::available_parallelism().ok().map(|n| n.get()),
                )
            })
            .flatten()
            .map(|size| Pool::new(size, &self.requests));
        let mut epoll = Epoll::new().unwrap();

        let _ = epoll.ctl(
            ControlOperation::Add,
            virtq_ev_fd,
            &EpollEvent::new(EventSet::IN, virtq_ev_fd as u64),
        );

        let _ = epoll.ctl(
            ControlOperation::Add,
            stop_ev_fd,
            &EpollEvent::new(EventSet::IN, stop_ev_fd as u64),
        );

        let mut epoll_events = vec![EpollEvent::new(EventSet::empty(), 0); 32];
        loop {
            match epoll.wait(epoll_events.len(), -1, epoll_events.as_mut_slice()) {
                Ok(ev_cnt) => {
                    for epoll_event in &epoll_events[0..ev_cnt] {
                        let source = epoll_event.fd();
                        let event_set = epoll_event.event_set();
                        match event_set {
                            EventSet::IN if source == virtq_ev_fd => {
                                if let Err(e) = self.event.read() {
                                    error!("Failed to get queue event: {e:?}");
                                } else {
                                    self.process_virtio_queues(pool.as_ref());
                                }
                            }
                            EventSet::IN if source == stop_ev_fd => {
                                debug!("stopping worker thread");
                                let _ = self.stop_fd.read();
                                return;
                            }
                            _ => {
                                log::warn!(
                                    "Received unknown event: {event_set:?} from fd: {source:?}"
                                );
                            }
                        }
                    }
                }
                Err(e) => {
                    debug!("failed to consume muxer epoll event: {e}");
                }
            }
        }
    }

    fn process_virtio_queues(&self, pool: Option<&Pool>) {
        let Requests { queue, mem, .. } = &*self.requests;
        loop {
            queue.lock().unwrap().disable_notification(mem).unwrap();
            while let Some(job) = self.requests.next() {
                self.requests
                    .handle(job, pool.and_then(|pool| pool.jobs.as_ref()));
            }
            if !queue.lock().unwrap().enable_notification(mem).unwrap() {
                break;
            }
        }
    }

    fn process_request(
        request_header: RequestHeader,
        mut reader: Reader,
        writer: &mut Writer,
        disk: &DiskProperties,
    ) -> result::Result<usize, RequestError> {
        match request_header.request_type {
            VIRTIO_BLK_T_IN => {
                let data_len = writer.available_bytes();
                let offset = request_header
                    .sector
                    .checked_mul(512)
                    .ok_or(RequestError::InvalidDataLength)?;
                if !data_len.is_multiple_of(512) {
                    Err(RequestError::InvalidDataLength)
                } else {
                    writer
                        .write_from_at(disk, data_len, offset)
                        .map_err(RequestError::WritingToDescriptor)
                }
            }
            VIRTIO_BLK_T_OUT => {
                let data_len = reader.available_bytes();
                let offset = request_header
                    .sector
                    .checked_mul(512)
                    .ok_or(RequestError::InvalidDataLength)?;
                if !data_len.is_multiple_of(512) {
                    Err(RequestError::InvalidDataLength)
                } else {
                    write_data(reader, disk, offset).map_err(RequestError::ReadingFromDescriptor)
                }
            }
            VIRTIO_BLK_T_FLUSH => match disk.cache_type() {
                CacheType::Writeback => disk
                    .sync()
                    .map(|()| 0)
                    .map_err(RequestError::FlushingToDisk),
                CacheType::Unsafe => Ok(0),
            },
            VIRTIO_BLK_T_GET_ID => {
                let data_len = writer.available_bytes();
                let disk_id = disk.image_id();
                if data_len < disk_id.len() {
                    Err(RequestError::InvalidDataLength)
                } else {
                    writer
                        .write_all(disk_id)
                        .map_err(RequestError::WritingToDescriptor)?;
                    Ok(disk_id.len())
                }
            }
            VIRTIO_BLK_T_DISCARD => {
                let discard_write_data: DiscardWriteData = reader
                    .read_obj()
                    .map_err(RequestError::ReadingFromDescriptor)?;
                let offset = discard_write_data
                    .sector
                    .checked_mul(512)
                    .ok_or(RequestError::InvalidDataLength)?;
                disk.file
                    .write()
                    .unwrap()
                    .discard_to_any(offset, discard_write_data.num_sectors as u64 * 512)
                    .map_err(RequestError::Discarding)?;
                Ok(0)
            }
            VIRTIO_BLK_T_WRITE_ZEROES => {
                let discard_write_data: DiscardWriteData = reader
                    .read_obj()
                    .map_err(RequestError::ReadingFromDescriptor)?;
                let offset = discard_write_data
                    .sector
                    .checked_mul(512)
                    .ok_or(RequestError::InvalidDataLength)?;
                let unmap = (discard_write_data.flags & VIRTIO_BLK_WRITE_ZEROES_FLAG_UNMAP) != 0;
                let mut diskfile = disk.file.write().unwrap();
                if unmap {
                    diskfile
                        .discard_to_zero(offset, discard_write_data.num_sectors as u64 * 512)
                        .map_err(RequestError::DiscardingToZero)?;
                } else {
                    diskfile
                        .write_zeroes(offset, discard_write_data.num_sectors as u64 * 512)
                        .map_err(RequestError::WritingZeroes)?;
                }
                Ok(0)
            }
            _ => Err(RequestError::UnknownRequest),
        }
    }
}

fn resolve_read_pool_size(
    requested: Option<NonZeroUsize>,
    available_parallelism: Option<usize>,
) -> Option<usize> {
    match requested {
        Some(requested) => available_parallelism
            .filter(|available| *available >= requested.get())
            .map(|_| requested.get()),
        None => Some(available_parallelism.map(|n| n.clamp(2, 8)).unwrap_or(4)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::legacy::DummyIrqChip;
    use crate::virtio::block::{Block, DiskFormat, SyncMode};
    use crate::virtio::descriptor_utils::{DescriptorType, create_descriptor_chain};
    use crate::virtio::queue::tests::VirtQueue;
    use std::fs;
    use tempfile::NamedTempFile;
    use utils::eventfd::EFD_NONBLOCK;
    use vm_memory::Bytes;

    /// The queue of up to 512 entries is at the start of guest memory, the buffers after it.
    const TABLE: GuestAddress = GuestAddress(0);
    const BUFFERS: u64 = 0x8000;

    /// A disk in a file, opened as a VM would open it.
    fn disk(content: &[u8]) -> (NamedTempFile, DiskProperties) {
        let mut backing = NamedTempFile::new().unwrap();
        backing.write_all(content).unwrap();
        let mut block = Block::new(
            "test".into(),
            None,
            CacheType::Writeback,
            backing.path().into(),
            DiskFormat::Raw,
            false,
            false,
            SyncMode::Relaxed,
            true,
            None,
        )
        .unwrap();
        (backing, block.take_disk())
    }

    fn requests(mem: &GuestMemoryMmap, queue: &VirtQueue, disk: DiskProperties) -> Arc<Requests> {
        let worker = BlockWorker::new(
            DeviceQueue::new(
                queue.create_queue(),
                Arc::new(EventFd::new(EFD_NONBLOCK).unwrap()),
            ),
            InterruptTransport::new(DummyIrqChip::new().into(), "block test".into()).unwrap(),
            mem.clone(),
            disk,
            EventFd::new(EFD_NONBLOCK).unwrap(),
            true,
            None,
        );
        worker.requests
    }

    /// Puts a request into guest memory: the header, `body` for the device, room for `answer` bytes and the status.
    fn request(
        mem: &GuestMemoryMmap,
        request_type: u32,
        sector: u64,
        body: &[u8],
        answer: usize,
    ) -> (Job, GuestAddress) {
        let header = RequestHeader {
            request_type,
            sector,
            ..Default::default()
        };
        let mut parts = vec![(DescriptorType::Readable, 16)];
        // Pieces of 4 kB, as a guest without large pages has them, but not more than fit in a chain.
        let piece = (body.len() / 64).next_multiple_of(4096).max(4096);
        parts.extend(
            body.chunks(piece)
                .map(|piece| (DescriptorType::Readable, piece.len() as u32)),
        );
        parts.push((DescriptorType::Writable, answer as u32 + 1));
        let chain = create_descriptor_chain(mem, TABLE, GuestAddress(BUFFERS), parts, 0).unwrap();
        mem.write_obj(header, GuestAddress(BUFFERS)).unwrap();
        mem.write_slice(body, GuestAddress(BUFFERS + 16)).unwrap();
        let answer_at = GuestAddress(BUFFERS + 16 + body.len() as u64);
        mem.write_slice(&vec![0xaa; answer + 1], answer_at).unwrap();
        (Job::new(chain), answer_at)
    }

    /// Does it here or in a pool that ends right after.
    fn run(requests: &Arc<Requests>, job: Job, pooled: bool) {
        let pool = pooled.then(|| Pool::new(2, requests));
        requests.handle(job, pool.as_ref().and_then(|pool| pool.jobs.as_ref()));
    }

    #[test]
    fn reads_keep_the_status_outside_the_data() {
        for pooled in [false, true] {
            for (len, sector, status, used) in [
                (512, 0, VIRTIO_BLK_S_OK, 513),
                (512, u64::MAX, VIRTIO_BLK_S_IOERR, 1),
                (511, 0, VIRTIO_BLK_S_IOERR, 1),
            ] {
                let mem = GuestMemoryMmap::from_ranges(&[(TABLE, 0x10000)]).unwrap();
                let queue = VirtQueue::new(TABLE, &mem, 16);
                let requests = requests(&mem, &queue, disk(&[0x11; 1024]).1);
                let (job, answer) = request(&mem, VIRTIO_BLK_T_IN, sector, &[], len);
                // What the guest does to the descriptors from now on changes nothing.
                mem.write_slice(&[0; 32], TABLE).unwrap();
                run(&requests, job, pooled);

                let mut got = vec![0; len + 1];
                mem.read_slice(&mut got, answer).unwrap();
                let data = if status == VIRTIO_BLK_S_OK {
                    0x11
                } else {
                    0xaa
                };
                assert!(got[..len].iter().all(|byte| *byte == data));
                assert_eq!(got[len], status as u8);
                assert_eq!(queue.used.idx.get(), 1);
                assert_eq!(queue.used.ring[0].get().len, used);
            }
        }
    }

    #[test]
    fn writes_of_every_size_and_place_arrive_whole() {
        const SIZE: usize = 2 << 20;
        let page = HOST_PAGE_BYTES as usize;
        for pooled in [false, true] {
            for at in [0, 512, 4096, page - 512, page, 3 * page + 4096] {
                for len in [512, 4096, 65536, 65536 + 512, 65536 + 2 * page, 1 << 20] {
                    let mem = GuestMemoryMmap::from_ranges(&[(TABLE, SIZE)]).unwrap();
                    let queue = VirtQueue::new(TABLE, &mem, 512);
                    let (file, disk) = disk(&vec![0x11; SIZE]);
                    let requests = requests(&mem, &queue, disk);
                    let body: Vec<u8> = (0..len).map(|i| (i / 512 * 7 + i % 251) as u8).collect();
                    let (job, answer) = request(&mem, VIRTIO_BLK_T_OUT, at as u64 / 512, &body, 0);
                    run(&requests, job, pooled);

                    assert_eq!(mem.read_obj::<u8>(answer).unwrap(), VIRTIO_BLK_S_OK as u8);
                    let got = fs::read(file.path()).unwrap();
                    assert_eq!(got.len(), SIZE);
                    assert!(got[at..at + len] == body, "{len} bytes at {at}");
                    let mut others = got[..at].iter().chain(&got[at + len..]);
                    assert!(others.all(|byte| *byte == 0x11), "{len} bytes at {at}");
                }
            }
        }
    }

    #[test]
    fn a_direct_write_replaces_what_the_page_cache_holds() {
        let mem = GuestMemoryMmap::from_ranges(&[(TABLE, 0x40000)]).unwrap();
        let queue = VirtQueue::new(TABLE, &mem, 64);
        let (file, disk) = disk(&[0; 0x20000]);
        let requests = requests(&mem, &queue, disk);
        // Small ones first, which stay in the page cache, then a large one over them, then small ones again.
        for (byte, sector, len) in [(1, 8, 4096), (2, 0, 0x20000), (3, 200, 512)] {
            let (job, _) = request(&mem, VIRTIO_BLK_T_OUT, sector, &vec![byte; len], 0);
            run(&requests, job, true);
        }
        let (job, answer) = request(&mem, VIRTIO_BLK_T_FLUSH, 0, &[], 0);
        run(&requests, job, true);
        assert_eq!(mem.read_obj::<u8>(answer).unwrap(), VIRTIO_BLK_S_OK as u8);
        let mut expected = vec![2; 0x20000];
        expected[200 * 512..201 * 512].fill(3);
        assert!(fs::read(file.path()).unwrap() == expected);
        let (job, answer) = request(&mem, VIRTIO_BLK_T_IN, 0, &[], 0x20000);
        run(&requests, job, true);
        let mut got = vec![0; 0x20000];
        mem.read_slice(&mut got, answer).unwrap();
        assert!(got == expected);
    }

    #[test]
    fn a_write_past_the_end_changes_nothing() {
        let mem = GuestMemoryMmap::from_ranges(&[(TABLE, 0x40000)]).unwrap();
        let queue = VirtQueue::new(TABLE, &mem, 64);
        let (file, disk) = disk(&[0x11; 0x20000]);
        let requests = requests(&mem, &queue, disk);
        for (sector, len) in [(8, 0x20000), (0x20000 / 512, 512), (u64::MAX / 512, 512)] {
            let (job, answer) = request(&mem, VIRTIO_BLK_T_OUT, sector, &vec![0x22; len], 0);
            run(&requests, job, true);
            assert_eq!(
                mem.read_obj::<u8>(answer).unwrap(),
                VIRTIO_BLK_S_IOERR as u8
            );
        }
        assert!(fs::read(file.path()).unwrap() == [0x11; 0x20000]);
    }

    #[test]
    fn a_pool_finishes_its_requests_before_it_ends() {
        let mem = GuestMemoryMmap::from_ranges(&[(TABLE, 0x10000)]).unwrap();
        let queue = VirtQueue::new(TABLE, &mem, 16);
        let requests = requests(&mem, &queue, disk(&[0x11; 1024]).1);
        let pool = Pool::new(2, &requests);
        for _ in 0..8 {
            let (job, _) = request(&mem, VIRTIO_BLK_T_IN, 1, &[], 512);
            requests.handle(job, pool.jobs.as_ref());
        }
        drop(pool);
        assert_eq!(queue.used.idx.get(), 8);
    }

    #[test]
    fn explicit_read_pool_size_requires_enough_available_parallelism() {
        assert_eq!(
            resolve_read_pool_size(NonZeroUsize::new(4), Some(4)),
            Some(4)
        );
        assert_eq!(resolve_read_pool_size(NonZeroUsize::new(5), Some(4)), None);
        assert_eq!(resolve_read_pool_size(NonZeroUsize::new(4), None), None);
    }

    #[test]
    fn automatic_read_pool_size_uses_existing_sizing() {
        assert_eq!(resolve_read_pool_size(None, Some(1)), Some(2));
        assert_eq!(resolve_read_pool_size(None, Some(16)), Some(8));
        assert_eq!(resolve_read_pool_size(None, None), Some(4));
    }

    #[test]
    fn sector_offset_overflow_is_rejected() {
        // 2^55 * 512 wraps to 0.
        let range = DiscardWriteData {
            sector: 1 << 55,
            num_sectors: 1,
            flags: 0,
        };
        for (request_type, sector, body) in [
            (VIRTIO_BLK_T_OUT, 1 << 55, vec![0xaa; 512]),
            (VIRTIO_BLK_T_WRITE_ZEROES, 0, range.as_slice().to_vec()),
            (VIRTIO_BLK_T_DISCARD, 0, range.as_slice().to_vec()),
        ] {
            let mem = GuestMemoryMmap::from_ranges(&[(TABLE, 0x10000)]).unwrap();
            let queue = VirtQueue::new(TABLE, &mem, 16);
            let (file, disk) = disk(&[0x11; 512]);
            let requests = requests(&mem, &queue, disk);
            let (job, answer) = request(&mem, request_type, sector, &body, 0);
            run(&requests, job, false);
            assert_eq!(
                mem.read_obj::<u8>(answer).unwrap(),
                VIRTIO_BLK_S_IOERR as u8
            );
            assert_eq!(fs::read(file.path()).unwrap(), [0x11; 512]);
        }
    }
}
