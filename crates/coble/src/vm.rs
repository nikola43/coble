//! Builds the virtual machine: one libkrun VMM inside this process.

use crate::{
    config::{Amd64, Config, sysctl},
    net,
};
use anyhow::{Context, Result};
use krun::{
    BalloonDevice, BlockDevice, CachePolicy, ConsoleDevice, DeviceManager, DiskFormat,
    FreePageReportingMode, FsDevice, KernelFormat, MmioDeviceManager, NetDevice, NetFlags, Payload,
    PermissionSemantics, RngDevice, TsiFlags, Vmm, VmmBuilder, VsockDevice,
};
use std::{
    fs::{self, File},
    path::Path,
    time::Instant,
};

#[path = "../../agent/src/proto.rs"]
pub mod proto;

/// The guest's PID 1, cross-compiled first by the Makefile so both ends always match.
const AGENT: &[u8] = include_bytes!("../../../out/coble-agent");

/// Memory Linux would set aside at boot: virtio needs no bounce buffers or contiguous areas, and
/// the hash tables are sized for a server with this much RAM. And pressure statistics, a tenth of
/// the cost of every process switch: Docker has no use for them (`"kernel_args": "psi=1"` brings
/// them back). Programs get their memory in pieces of 16 kB, the Mac's page size, which takes a
/// quarter of the page faults and no more memory. `2M` is named because all others are off then.
const SMALL: &str = "swiotlb=noforce cma=0 dhash_entries=131072 ihash_entries=65536 psi=0 \
                     thp_anon=16K:always;2M:inherit \
                     page_reporting.page_reporting_order=7"; // 512 kB: RECLAIM_BLOCK_SIZE in vendor/krun-devices

pub fn build(cfg: &Config) -> Result<Vmm<'static>> {
    let t = Instant::now();
    let (net_fd, mac) = net::start(cfg.octets()?)?;

    let guest = cfg.guest_dir()?;
    let initrd = cfg.path("initrd");
    fs::write(&initrd, initramfs(cfg)).context("writing the initramfs")?;
    let s = &cfg.subnet;
    // Counting the kernel's own memory for each container slows down every packet, pipe and process.
    // Without it, limits and `docker stats` cover what the programs use.
    let uncounted = match cfg.kernel_args.contains("cgroup.memory=") {
        true => "", // `"kernel_args": "cgroup.memory="` counts it
        false => "cgroup.memory=nokmem,nosocket",
    };
    // Tasks that work and wait in turns stay on as many CPUs as the Mac has fast cores: the kernel
    // patch says why. ponytail: only where most cores are fast, which is what I could measure.
    let (fast, all) = (
        sysctl::<u32>(c"hw.perflevel0.logicalcpu"),
        sysctl::<u32>(c"hw.logicalcpu"),
    );
    let wake_cpus = if fast * 2 > all { fast } else { all };
    let cmdline = format!(
        "console=hvc0 quiet panic=-1 rdinit=/init {SMALL} {uncounted} wake_cpus={wake_cpus} \
         ip={s}.2::{s}.1:255.255.255.0:coble:eth0:off:{s}.1 {}",
        cfg.kernel_args
    );
    let payload = Payload::load_external(
        &guest.join("Image"),
        KernelFormat::Raw,
        Some(&initrd),
        &cmdline,
    )?;

    let mut devices = MmioDeviceManager::new();
    let mut console = ConsoleDevice::builder();
    console.add_default_console(None, None, None)?; // the guest's output joins our own log
    devices.add(console.build()?);
    devices.add(RngDevice::new()?);

    // Pages the guest frees go straight back to macOS.
    let mut balloon = BalloonDevice::new()?;
    balloon.set_free_page_reporting_mode(FreePageReportingMode::Replace);
    devices.add(balloon);

    let mut root = BlockDevice::new("root", &guest.join("rootfs.erofs"), DiskFormat::Raw)?;
    root.set_read_only(true);
    devices.add(root);
    let mut data = BlockDevice::new("data", &cfg.path("data.img"), DiskFormat::Raw)?;
    data.set_parallel_reads(true);
    devices.add(data);

    let (features, flags) = (net::FEATURES, NetFlags::VNET_HDR);
    devices.add(NetDevice::new_unixgram_fd(
        "net0", net_fd, mac, features, flags,
    )?);

    let mut vsock = VsockDevice::new(3, TsiFlags::empty())?;
    for (port, socket, listen) in [
        (proto::PORT_DOCKER, "vm.sock", true),
        (proto::PORT_CTL, "ctl.sock", true),
        (proto::PORT_UP, "up.sock", false),
        (proto::PORT_HOST, "host.sock", false),
    ] {
        let path = cfg.path(socket);
        if listen {
            let _ = fs::remove_file(&path); // left behind if the last run was killed
        }
        vsock.add_unix_port(port, &path, listen);
    }
    devices.add(vsock);

    for (i, share) in cfg.shares.iter().enumerate() {
        let mut fs = FsDevice::new(&format!("share{i}"), Path::new(share))
            .with_context(|| format!("sharing {share}"))?;
        fs.set_cache_policy(CachePolicy::KeepUnchanged)?;
        fs.set_cache_timeouts(cfg.fs_timeout_ms, cfg.fs_timeout_ms)?;
        // Plain Mac permissions, no extra metadata on the user's files.
        fs.set_permission_semantics(PermissionSemantics::LinuxSimplifiedFixedOwner)?;
        fs.set_fixed_owner(0, 0)?;
        if cfg.dax_mib > 0 {
            fs.set_dax_window_size(cfg.dax_mib << 20);
        }
        devices.add(fs);
    }

    log::debug!("devices ready at {:?}", t.elapsed());
    let mut vm = VmmBuilder::new();
    vm.vcpus(cfg.cpus)?
        .ram_mib(cfg.memory_mib)?
        .payload(payload)
        .devices(devices);
    let vm = vm.build()?;
    log::debug!("VM created at {:?}", t.elapsed());
    Ok(vm)
}

/// The data disk, ours alone for as long as the file is open: a second VM writing to it would
/// destroy every image and volume. Its size is only a ceiling: blocks exist once written and
/// vanish when discarded.
pub fn data_disk(cfg: &Config) -> Result<File> {
    let path = cfg.path("data.img");
    let disk = File::options().append(true).create(true).open(&path);
    let disk = disk.context("opening the data disk")?;
    disk.try_lock()
        .with_context(|| format!("another engine is using {}", path.display()))?;
    if disk.metadata()?.len() == 0 {
        disk.set_len(cfg.disk_gib << 30)
            .context("sizing the data disk")?;
    }
    Ok(disk)
}

fn initramfs(cfg: &Config) -> Vec<u8> {
    let dax = if cfg.dax_mib > 0 { "dax=always" } else { "-" };
    let shares = cfg.shares.iter().enumerate();
    let config: String = shares
        .map(|(i, path)| format!("share share{i} {dax} {path}\n"))
        .chain((cfg.amd64 == Amd64::Qemu).then(|| "amd64 qemu\n".into()))
        .collect();

    let mut out = Vec::with_capacity(AGENT.len() + 4096);
    cpio(&mut out, "dev", 0o040755, (0, 0), b"");
    cpio(&mut out, "dev/console", 0o020600, (5, 1), b"");
    cpio(&mut out, "init", 0o100755, (0, 0), AGENT);
    cpio(
        &mut out,
        &proto::CONFIG_PATH[1..],
        0o100644,
        (0, 0),
        config.as_bytes(),
    );
    cpio(&mut out, "TRAILER!!!", 0, (0, 0), b"");
    out
}

/// Appends one entry in the kernel's `newc` archive format.
fn cpio(out: &mut Vec<u8>, name: &str, mode: u32, dev: (u32, u32), data: &[u8]) {
    let (inode, size, name_len) = (
        out.len() as u32 + 1,
        data.len() as u32,
        name.len() as u32 + 1,
    );
    let fields = [
        inode, mode, 0, 0, 1, 0, size, 0, 0, dev.0, dev.1, name_len, 0,
    ];
    out.extend_from_slice(b"070701");
    out.extend(fields.iter().flat_map(|f| format!("{f:08x}").into_bytes()));
    for part in [&[name.as_bytes(), b"\0"].concat(), data] {
        out.extend_from_slice(part);
        out.resize(out.len().next_multiple_of(4), 0);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn cpio_is_readable_by_a_real_cpio() {
        use std::{io::Write, process::*};
        let mut archive = Vec::new();
        super::cpio(&mut archive, "init", 0o100755, (0, 0), b"hello");
        super::cpio(
            &mut archive,
            "config",
            0o100644,
            (0, 0),
            b"share a - /Users/some one\n",
        );
        super::cpio(&mut archive, "TRAILER!!!", 0, (0, 0), b"");
        let mut p = Command::new("cpio")
            .args(["-itv", "--quiet"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        p.stdin.take().unwrap().write_all(&archive).unwrap();
        let out = p.wait_with_output().unwrap();
        let listing = String::from_utf8(out.stdout).unwrap();
        assert!(out.status.success(), "{listing}");
        assert!(
            listing.contains("-rwxr-xr-x") && listing.contains("init"),
            "{listing}"
        );
        assert!(listing.contains("config"), "{listing}");
    }
}
