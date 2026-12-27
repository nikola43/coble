//! `<container>.coble.local` for every running container, and `<service>.<project>.coble.local` for
//! those of a Compose project: all their ports, without publishing any. The Mac's own resolver gives
//! out these names, so this needs no administrator. The agent's `names` has the other half.

use crate::{
    config::Config,
    daemon::{Container, ctl},
};
use anyhow::{Result, bail};
use std::{
    collections::{BTreeMap, HashMap, btree_map::Entry},
    ffi::{CString, c_char, c_void},
    net::Ipv4Addr,
    ptr::null_mut,
};

/// The addresses of containers end in this and up.
const FIRST: u8 = 128;

#[derive(Default)]
pub struct Names {
    /// By container id, so that a container keeps its address while it runs.
    numbers: HashMap<String, u8>,
    told: String,
    bonjour: Option<Bonjour>,
    records: BTreeMap<String, (u8, Record)>,
}

impl Names {
    pub async fn update(&mut self, cfg: &Config, running: &[Container]) -> Result<()> {
        let (request, names) = self.assign(running);
        if request == self.told {
            return Ok(());
        }
        let reply = ctl(cfg, &request).await?;
        if reply != "ok" {
            bail!("the guest does not take names: {reply}");
        }
        self.told = request;

        if self.bonjour.is_none() {
            self.bonjour = Some(Bonjour::new()?);
        }
        let Some(bonjour) = &self.bonjour else {
            return Ok(());
        };
        self.records.retain(|name, (number, record)| {
            let keep = names.get(name) == Some(number);
            if !keep {
                bonjour.remove(record);
            }
            keep
        });
        let [a, b, c] = cfg.octets()?;
        for (name, number) in names {
            if let Entry::Vacant(new) = self.records.entry(name) {
                let name = format!("{}.coble.local", new.key());
                new.insert((number, bonjour.add(&name, [a, b, c, number])?));
            }
        }
        Ok(())
    }

    /// The request for the agent, and which name gets which number.
    fn assign(&mut self, running: &[Container]) -> (String, BTreeMap<String, u8>) {
        self.numbers
            .retain(|id, _| running.iter().any(|c| c.id == *id));
        let (mut request, mut names) = ("names\n".to_string(), BTreeMap::new());
        for c in running {
            let used = |n: &u8| self.numbers.values().any(|u| u == n);
            let number = match self.numbers.get(&c.id) {
                Some(number) => *number,
                None => match (FIRST..255).find(|n| !used(n)) {
                    Some(free) => free,
                    None => break, // 127 containers have a name
                },
            };
            self.numbers.insert(c.id.clone(), number);
            let mut own = c.dns_names();
            own.retain(|name| !names.contains_key(name)); // the first one keeps it
            // In the host's network, a container is where the agent is.
            let ip = c.ip().unwrap_or("127.0.0.1");
            let mut ports: Vec<_> = c.tcp_ports().map(|p| p.to_string()).collect();
            ports.dedup();
            request += &format!("{number} {ip} {} {}\n", ports.join(","), own.join(" "));
            names.extend(own.into_iter().map(|name| (name, number)));
        }
        (request, names)
    }
}

// ---------------------------------------------------------------------------------------------
// Bonjour, but only on this Mac: the network does not hear of these names.

type Callback = extern "C" fn(*mut c_void, *mut c_void, u32, i32, *mut c_void);

unsafe extern "C" {
    fn DNSServiceCreateConnection(service: *mut *mut c_void) -> i32;
    fn DNSServiceSetDispatchQueue(service: *mut c_void, queue: *mut c_void) -> i32;
    fn DNSServiceRefDeallocate(service: *mut c_void);
    fn DNSServiceRegisterRecord(
        service: *mut c_void,
        record: *mut *mut c_void,
        flags: u32,
        interface: u32,
        name: *const c_char,
        kind: u16,
        class: u16,
        len: u16,
        data: *const c_void,
        ttl: u32,
        callback: Callback,
        context: *mut c_void,
    ) -> i32;
    fn DNSServiceRemoveRecord(service: *mut c_void, record: *mut c_void, flags: u32) -> i32;
    fn dispatch_get_global_queue(identifier: isize, flags: usize) -> *mut c_void;
}

struct Bonjour(*mut c_void);
struct Record([*mut c_void; 2]);
// SAFETY: both are handles of a library that locks for itself.
unsafe impl Send for Bonjour {}
unsafe impl Sync for Bonjour {}
unsafe impl Send for Record {}
unsafe impl Sync for Record {}

impl Bonjour {
    fn new() -> Result<Self> {
        let mut service = null_mut();
        // SAFETY: an out-pointer to a local; the queue is a global one.
        let error = unsafe {
            match DNSServiceCreateConnection(&mut service) {
                0 => DNSServiceSetDispatchQueue(service, dispatch_get_global_queue(0, 0)),
                error => error,
            }
        };
        if error != 0 {
            bail!("no connection to Bonjour ({error})");
        }
        Ok(Self(service))
    }

    fn add(&self, name: &str, address: [u8; 4]) -> Result<Record> {
        const UNIQUE: u32 = 0x20;
        const THIS_MAC_ONLY: u32 = u32::MAX;
        const A: u16 = 1;
        const AAAA: u16 = 28;
        let name = CString::new(name)?;
        // In a network with IPv6, macOS asks for such an address too, and waits five seconds for
        // the answer. This is the same address: programs get to see only the first record.
        let mapped = Ipv4Addr::from(address).to_ipv6_mapped().octets();
        let mut record = Record([null_mut(); 2]);
        let data = [(A, &address[..]), (AAAA, &mapped[..])];
        for (handle, (kind, address)) in record.0.iter_mut().zip(data) {
            // SAFETY: the library copies the name and the address before it returns.
            let error = unsafe {
                DNSServiceRegisterRecord(
                    self.0,
                    handle,
                    UNIQUE,
                    THIS_MAC_ONLY,
                    name.as_ptr(),
                    kind,
                    1, // IN
                    address.len() as u16,
                    address.as_ptr().cast(),
                    1,
                    registered,
                    null_mut(),
                )
            };
            if error != 0 {
                self.remove(&record);
                bail!("Bonjour does not take the name {name:?} ({error})");
            }
        }
        Ok(record)
    }

    fn remove(&self, record: &Record) {
        for handle in record.0.iter().filter(|handle| !handle.is_null()) {
            // SAFETY: a record of this connection that was not removed before.
            unsafe { DNSServiceRemoveRecord(self.0, *handle, 0) };
        }
    }
}

impl Drop for Bonjour {
    fn drop(&mut self) {
        // SAFETY: created in `new` and not used after this.
        unsafe { DNSServiceRefDeallocate(self.0) };
    }
}

extern "C" fn registered(_: *mut c_void, _: *mut c_void, _: u32, error: i32, _: *mut c_void) {
    if error != 0 {
        log::warn!("Bonjour refused a container's name ({error})");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn containers_keep_their_number_and_names_are_unique() {
        let parse = |json: &str| serde_json::from_str::<Vec<Container>>(json).unwrap();
        let web = r#"{"Id":"a","Names":["/shop-web-1"],"Ports":[{"PrivatePort":80,"Type":"tcp"}],
            "Labels":{"com.docker.compose.service":"web","com.docker.compose.project":"shop"},
            "NetworkSettings":{"Networks":{"shop":{"IPAddress":"172.18.0.2"}}}}"#;
        let host = r#"{"Id":"b","Names":["/Host_1"],"Ports":[],"Labels":{},
            "NetworkSettings":{"Networks":{"host":{"IPAddress":""}}}}"#;
        let mut names = Names::default();
        let (request, given) = names.assign(&parse(&format!("[{web},{host}]")));
        let want = "names\n128 172.18.0.2 80 shop-web-1 web.shop\n129 127.0.0.1  host_1\n";
        assert_eq!(request, want);
        assert_eq!(given["web.shop"], 128);
        let (request, _) = names.assign(&parse(&format!("[{host}]")));
        assert_eq!(request, "names\n129 127.0.0.1  host_1\n");
        let twin = web.replace(r#""a""#, r#""c""#);
        let (request, _) = names.assign(&parse(&format!("[{host},{web},{twin}]")));
        assert!(request.ends_with("130 172.18.0.2 80 \n"), "{request}");
    }
}
