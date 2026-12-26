// Changed for Coble: see patches/krun-devices.patch.

use std::any::Any;
use std::collections::HashMap;
use std::num::Wrapping;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use super::super::Queue as VirtQueue;
use super::defs;
use super::defs::uapi;
use super::muxer::{MuxerRx, push_packet};
use super::muxer_rxq::MuxerRxQ;
use super::packet::{TsiAcceptReq, TsiConnectReq, TsiListenReq, VsockPacket};
use super::proxy::{AsRawFd, OwnedFd, Proxy, ProxyError, ProxyStatus, ProxyUpdate, RawFd, RecvPkt};
use super::send_queue::SendQueue;

#[cfg(windows)]
use utils::epoll::Epoll;
use utils::epoll::EventSet;
use vm_memory::GuestMemoryMmap;

#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix as sys;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as sys;

#[cfg(unix)]
const READ_EVENTS: EventSet = EventSet::IN;
#[cfg(windows)]
use windows::READ_EVENTS;

#[cfg(unix)]
const WRITE_EVENTS: EventSet = EventSet::OUT;
#[cfg(windows)]
const WRITE_EVENTS: EventSet = EventSet::OUT.union(EventSet::HANG_UP);

const SHUTDOWN_MASK: u32 = uapi::VSOCK_FLAGS_SHUTDOWN_RCV | uapi::VSOCK_FLAGS_SHUTDOWN_SEND;

// Fields are marked pub(crate) so the OS submodules can access them
pub struct UnixProxy {
    pub(crate) id: u64,
    pub(crate) cid: u64,
    pub(crate) fd: OwnedFd,
    pub status: ProxyStatus,
    pub(crate) mem: GuestMemoryMmap,
    pub(crate) queue: Arc<Mutex<VirtQueue>>,
    pub(crate) rxq: Arc<Mutex<MuxerRxQ>>,
    pub(crate) path: PathBuf,
    pub(crate) peer_port: u32,
    pub(crate) local_port: u32,
    pub(crate) peer_shutdown: u32,
    pub(crate) host_read_closed: bool,
    send_queue: SendQueue,
    /// The guest shut down its send side while the queue still had data.
    #[cfg(unix)]
    pub(crate) shutdown_write_pending: bool,
    pub(crate) peer_fwd_cnt: Wrapping<u32>,
    pub(crate) peer_buf_alloc: u32,
    pub(crate) tx_cnt: Wrapping<u32>,
    #[cfg(unix)]
    pub(crate) last_tx_cnt_sent: Wrapping<u32>,
    pub(crate) push_cnt: Wrapping<u32>,
    pub(crate) rx_cnt: Wrapping<u32>,
    rx_starved: bool,
    /// What the guest gets before anything from the host socket.
    first: Vec<u8>,
    guard: Option<Box<dyn Any + Send>>,
}

impl UnixProxy {
    #[cfg(unix)]
    pub(super) fn set_handoff(&mut self, first: Vec<u8>, guard: Box<dyn Any + Send>) {
        sys::prepare(&self.fd);
        self.first = first;
        self.guard = Some(guard);
    }

    fn has_pending_tx(&self) -> bool {
        !self.send_queue.is_empty()
    }

    fn event_interest(&self) -> EventSet {
        let mut events = EventSet::empty();
        let receive_open = !self.host_read_closed;
        #[cfg(unix)]
        let receive_open = receive_open && self.peer_shutdown != SHUTDOWN_MASK;
        #[cfg(windows)]
        let receive_open = receive_open && self.peer_shutdown & uapi::VSOCK_FLAGS_SHUTDOWN_RCV == 0;
        if self.status == ProxyStatus::Connected && receive_open && !self.rx_starved {
            events |= READ_EVENTS;
            // There may be nothing to read before the guest has got it. A socket that can be
            // written to is always an event.
            if !self.first.is_empty() {
                events |= WRITE_EVENTS;
            }
        }
        if self.has_pending_tx() {
            events |= WRITE_EVENTS;
        }
        events
    }

    fn polling_change(&self, previous: EventSet) -> Option<(u64, RawFd, EventSet)> {
        let events = self.event_interest();
        (events != previous).then(|| (self.id, self.as_raw_fd(), events))
    }

    fn close(&mut self) -> ProxyUpdate {
        self.push_reset();
        ProxyUpdate {
            signal_queue: true,
            ..self.reset()
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: u64,
        cid: u64,
        local_port: u32,
        mem: GuestMemoryMmap,
        queue: Arc<Mutex<VirtQueue>>,
        rxq: Arc<Mutex<MuxerRxQ>>,
        path: PathBuf,
    ) -> Result<Self, ProxyError> {
        let fd = sys::create_socket(id)?;
        let send_budget = rxq.lock().unwrap().send_budget.clone();
        Ok(UnixProxy {
            id,
            cid,
            fd,
            status: ProxyStatus::Idle,
            mem,
            queue,
            rxq,
            path,
            peer_port: 0,
            local_port,
            peer_shutdown: 0,
            host_read_closed: false,
            send_queue: SendQueue::new(defs::CONN_TX_BUF_SIZE, send_budget),
            #[cfg(unix)]
            shutdown_write_pending: false,
            peer_fwd_cnt: Wrapping(0),
            peer_buf_alloc: 0,
            tx_cnt: Wrapping(0),
            #[cfg(unix)]
            last_tx_cnt_sent: Wrapping(0),
            push_cnt: Wrapping(0),
            rx_cnt: Wrapping(0),
            rx_starved: false,
            first: Vec::new(),
            guard: None,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new_reverse(
        id: u64,
        cid: u64,
        local_port: u32,
        peer_port: u32,
        fd: OwnedFd,
        mem: GuestMemoryMmap,
        queue: Arc<Mutex<VirtQueue>>,
        rxq: Arc<Mutex<MuxerRxQ>>,
    ) -> Self {
        debug!("new_reverse: id={id} local_port={local_port} peer_port={peer_port}");
        let send_budget = rxq.lock().unwrap().send_budget.clone();
        UnixProxy {
            id,
            cid,
            local_port,
            peer_port,
            peer_shutdown: 0,
            host_read_closed: false,
            send_queue: SendQueue::new(defs::CONN_TX_BUF_SIZE, send_budget),
            #[cfg(unix)]
            shutdown_write_pending: false,
            fd,
            status: ProxyStatus::ReverseInit,
            mem,
            queue,
            rxq,
            rx_cnt: Wrapping(0),
            rx_starved: false,
            first: Vec::new(),
            guard: None,
            tx_cnt: Wrapping(0),
            #[cfg(unix)]
            last_tx_cnt_sent: Wrapping(0),
            peer_buf_alloc: 0,
            peer_fwd_cnt: Wrapping(0),
            push_cnt: Wrapping(0),
            path: Default::default(),
        }
    }

    pub(crate) fn push_reset(&self) {
        debug!(
            "push_reset: id: {}, peer_port: {}, local_port: {}",
            self.id, self.peer_port, self.local_port
        );

        let rx = MuxerRx::Reset {
            local_port: self.local_port,
            peer_port: self.peer_port,
        };

        push_packet(self.cid, rx, &self.rxq, &self.queue, &self.mem);
    }

    pub(crate) fn push_op_response(&self) {
        let rx = MuxerRx::OpResponse {
            local_port: self.local_port,
            peer_port: self.peer_port,
        };
        push_packet(self.cid, rx, &self.rxq, &self.queue, &self.mem);
    }

    pub(crate) fn connect_mapped(&mut self, pkt: &VsockPacket) -> ProxyUpdate {
        self.peer_buf_alloc = pkt.buf_alloc();
        self.peer_fwd_cnt = Wrapping(pkt.fwd_cnt());
        self.local_port = pkt.dst_port();
        self.peer_port = pkt.src_port();
        sys::do_connect(self)
    }

    pub(crate) fn peer_avail_credit(&self) -> usize {
        (Wrapping(self.peer_buf_alloc) - (self.rx_cnt - self.peer_fwd_cnt)).0 as usize
    }

    pub fn recv_pkt(&mut self) -> (bool, bool) {
        let mut have_used = false;
        let mut wait_credit = false;
        // One buffer for a short message, and many at once for a stream of data.
        let mut most = 1;
        let mut queue = self.queue.lock().unwrap();

        while !self.host_read_closed {
            let credit = self.peer_avail_credit();
            if credit == 0 {
                wait_credit = true;
                break;
            }
            let mut pkts = Vec::with_capacity(most);
            let mut room = 0;
            let mut bad_buffer = None;
            while pkts.len() < most && room < credit {
                let Some(head) = queue.pop_or_ask(&self.mem) else {
                    break;
                };
                match VsockPacket::from_rx_virtq_head(&head) {
                    Ok(pkt) => {
                        room += pkt.capacity();
                        pkts.push((head.index, pkt));
                    }
                    Err(e) => {
                        debug!("recv_pkt: RX queue error: {e:?}");
                        bad_buffer = Some(head.index);
                        break;
                    }
                }
            }
            if pkts.is_empty() {
                // A head that cannot hold a packet is returned to the guest empty
                // instead of being parked at the queue head, where a readable host
                // socket would trip the event loop forever.
                if let Some(index) = bad_buffer {
                    have_used = true;
                    if let Err(e) = queue.add_used(&self.mem, index, 0) {
                        error!("failed to add used elements to the queue: {e:?}");
                    }
                    continue;
                }
                self.rx_starved = true;
                break;
            }

            let was_first = !self.first.is_empty();
            let received = match take_first(&mut self.first, &mut pkts[0].1) {
                Some(first) => Ok(first),
                None => sys::recv_to_pkts(self, &mut pkts, room.min(credit)),
            };
            let mut used = 0;
            let mut more = false;
            match received {
                Ok(RecvPkt::Read(mut left)) => {
                    self.rx_cnt += Wrapping(left as u32);
                    more = was_first || (left == room && most < MOST_BUFFERS);
                    most = (most * 8).min(MOST_BUFFERS);
                    for (_, pkt) in &mut pkts {
                        let len = left.min(pkt.capacity());
                        if len == 0 {
                            break;
                        }
                        self.init_data_pkt(pkt);
                        pkt.set_len(len as u32);
                        left -= len;
                        used += 1;
                    }
                }
                // The host side stopped writing, but it may still read the
                // guest's reply: send a send-only shutdown, ordered after
                // the data already pushed, instead of a reset.
                Ok(RecvPkt::Close) => {
                    self.host_read_closed = true;
                    let pkt = &mut pkts[0].1;
                    self.init_data_pkt(pkt);
                    pkt.set_op(uapi::VSOCK_OP_SHUTDOWN)
                        .set_flags(uapi::VSOCK_FLAGS_SHUTDOWN_SEND)
                        .set_len(0);
                    used = 1;
                }
                Ok(_) => {}
                Err(e) => {
                    debug!("recv_pkt: socket error: {e}");
                    self.status = ProxyStatus::Closed;
                }
            }
            for _ in used..pkts.len() + usize::from(bad_buffer.is_some()) {
                queue.undo_pop();
            }
            for (index, pkt) in pkts.into_iter().take(used) {
                have_used = true;
                let len = pkt.finish_rx().unwrap_or(0);
                self.push_cnt += Wrapping(len);
                if let Err(e) = queue.add_used(&self.mem, index, len) {
                    error!("failed to add used elements to the queue: {e:?}");
                }
            }
            if !more {
                break;
            }
        }

        debug!("recv_pkt: have_used={have_used}");
        (have_used, wait_credit)
    }

    pub(crate) fn init_data_pkt(&self, pkt: &mut VsockPacket) {
        debug!(
            "init_data_pkt: id={}, local_port={}, peer_port={}",
            self.id, self.local_port, self.peer_port
        );

        pkt.set_op(uapi::VSOCK_OP_RW)
            .set_src_cid(uapi::VSOCK_HOST_CID)
            .set_dst_cid(self.cid)
            .set_src_port(self.local_port)
            .set_dst_port(self.peer_port)
            .set_type(uapi::VSOCK_TYPE_STREAM)
            .set_buf_alloc(defs::CONN_TX_BUF_SIZE as u32)
            .set_fwd_cnt(self.tx_cnt.0);
    }
}

fn take_first(first: &mut Vec<u8>, pkt: &mut VsockPacket) -> Option<RecvPkt> {
    let buf = pkt.buf_mut().filter(|_| !first.is_empty())?;
    let len = first.len().min(buf.len());
    buf[..len].copy_from_slice(&first[..len]);
    first.drain(..len);
    Some(RecvPkt::Read(len))
}

impl Proxy for UnixProxy {
    fn id(&self) -> u64 {
        self.id
    }

    fn status(&self) -> ProxyStatus {
        self.status
    }

    fn connect(
        &mut self,
        pkt: &VsockPacket,
        _req: TsiConnectReq,
        #[cfg(windows)] _epoll: &Epoll,
        #[cfg(windows)] _poll_token: u64,
    ) -> ProxyUpdate {
        self.connect_mapped(pkt)
    }

    fn confirm_connect(&mut self, pkt: &VsockPacket) -> Option<ProxyUpdate> {
        sys::confirm_connect(self, pkt)
    }

    fn getname(&mut self, _pkt: &VsockPacket, _peer: bool) {
        todo!();
    }

    fn sendmsg(&mut self, pkt: &VsockPacket) -> ProxyUpdate {
        if self.status == ProxyStatus::Closed {
            return ProxyUpdate::default();
        }
        sys::sendmsg(self, pkt)
    }

    fn listen(
        &mut self,
        _pkt: &VsockPacket,
        _req: TsiListenReq,
        _host_port_map: &Option<HashMap<u16, u16>>,
    ) -> ProxyUpdate {
        todo!();
    }

    fn accept(&mut self, _req: TsiAcceptReq) -> ProxyUpdate {
        todo!();
    }

    fn update_peer_credit(&mut self, pkt: &VsockPacket) -> ProxyUpdate {
        self.peer_buf_alloc = pkt.buf_alloc();
        self.peer_fwd_cnt = Wrapping(pkt.fwd_cnt());

        if self.host_read_closed
            || self.status != ProxyStatus::WaitingCreditUpdate
            || self.peer_avail_credit() == 0
        {
            return ProxyUpdate::default();
        }

        let previous = self.event_interest();
        self.status = ProxyStatus::Connected;
        ProxyUpdate {
            polling: self.polling_change(previous),
            ..Default::default()
        }
    }

    fn push_op_request(&self) -> bool {
        sys::push_op_request(self)
    }

    fn process_op_response(&mut self, pkt: &VsockPacket) -> ProxyUpdate {
        if self.status == ProxyStatus::Closed {
            return ProxyUpdate::default();
        }
        sys::process_op_response(self, pkt)
    }

    fn enqueue_accept(&mut self) {
        todo!();
    }

    fn shutdown(&mut self, pkt: &VsockPacket) -> ProxyUpdate {
        let shutdown = pkt.flags() & SHUTDOWN_MASK;
        if shutdown == 0 || self.peer_shutdown == SHUTDOWN_MASK {
            return ProxyUpdate::default();
        }

        let previous = self.event_interest();
        self.peer_shutdown |= shutdown;
        sys::do_shutdown(self, pkt);

        if self.peer_shutdown == SHUTDOWN_MASK && !self.has_pending_tx() {
            return self.close();
        }
        ProxyUpdate {
            polling: self.polling_change(previous),
            ..Default::default()
        }
    }

    fn release(&mut self) -> ProxyUpdate {
        sys::release(self)
    }

    fn reset(&mut self) -> ProxyUpdate {
        let update = self.release();
        self.status = ProxyStatus::Closed;
        ProxyUpdate {
            polling: Some((self.id, self.as_raw_fd(), EventSet::empty())),
            ..update
        }
    }

    fn process_event(&mut self, evset: EventSet) -> ProxyUpdate {
        if self.status == ProxyStatus::Closed {
            return ProxyUpdate::default();
        }
        sys::process_event(self, evset)
    }

    fn resume_rx(&mut self) -> Option<(u64, RawFd, EventSet)> {
        let previous = self.event_interest();
        self.rx_starved = false;
        self.polling_change(previous)
    }
}

impl AsRawFd for UnixProxy {
    fn as_raw_fd(&self) -> RawFd {
        sys::as_raw_fd(self)
    }
}

/// 256 KB with the buffers of 4 KB that Linux uses.
const MOST_BUFFERS: usize = 64;

pub struct UnixAcceptorProxy {
    id: u64,
    fd: OwnedFd,
    peer_port: u32,
    #[cfg(unix)]
    path: PathBuf,
    #[cfg(unix)]
    identity: (u64, u64),
}

impl UnixAcceptorProxy {
    pub fn new(id: u64, path: &Path, peer_port: u32) -> Result<Self, ProxyError> {
        sys::new_acceptor_proxy(id, path, peer_port)
    }
}

impl Proxy for UnixAcceptorProxy {
    fn id(&self) -> u64 {
        self.id
    }
    fn status(&self) -> ProxyStatus {
        ProxyStatus::WaitingOnAccept
    }
    fn connect(
        &mut self,
        _: &VsockPacket,
        _: TsiConnectReq,
        #[cfg(windows)] _: &Epoll,
        #[cfg(windows)] _: u64,
    ) -> ProxyUpdate {
        unreachable!()
    }
    fn getname(&mut self, _: &VsockPacket, _: bool) {
        unreachable!()
    }
    fn sendmsg(&mut self, _: &VsockPacket) -> ProxyUpdate {
        unreachable!()
    }
    fn listen(
        &mut self,
        _: &VsockPacket,
        _: TsiListenReq,
        _: &Option<HashMap<u16, u16>>,
    ) -> ProxyUpdate {
        unreachable!()
    }
    fn accept(&mut self, _: TsiAcceptReq) -> ProxyUpdate {
        unreachable!()
    }
    fn update_peer_credit(&mut self, _: &VsockPacket) -> ProxyUpdate {
        unreachable!()
    }
    fn process_op_response(&mut self, _: &VsockPacket) -> ProxyUpdate {
        unreachable!()
    }
    fn release(&mut self) -> ProxyUpdate {
        unreachable!()
    }
    fn process_event(&mut self, evset: EventSet) -> ProxyUpdate {
        sys::process_acceptor_event(self, evset)
    }
}

impl AsRawFd for UnixAcceptorProxy {
    fn as_raw_fd(&self) -> RawFd {
        sys::as_raw_acceptor_fd(self)
    }
}
