//! `~/.coble/config.json`. Every field is optional; missing ones take the defaults below.

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::{
    ffi::CStr,
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub cpus: u8,
    /// A ceiling, not a reservation: memory is committed on use and returned when freed.
    pub memory_mib: u32,
    /// Also a ceiling: the disk file is sparse.
    pub disk_gib: u64,
    /// Power the VM off after this long with no container and no client. 0 keeps it on.
    pub idle_secs: u64,
    /// Host folders visible in the VM, at the same path.
    pub shares: Vec<String>,
    /// Bind published ports on every interface instead of only localhost.
    pub lan: bool,
    /// First three octets of the VM's private network.
    pub subnet: String,
    /// How long the guest may trust a cached file attribute or name.
    pub fs_timeout_ms: u32,
    /// Per-share window for mapping host file pages straight into the guest. 0 disables it.
    pub dax_mib: u64,
    pub kernel_args: String,
    /// What runs programs for amd64. QEMU is about seven times slower than FEX, for what FEX can't run.
    pub amd64: Amd64,
    #[serde(skip)]
    pub home: PathBuf,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Amd64 {
    Fex,
    Qemu,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            cpus: std::thread::available_parallelism().map_or(4, |n| n.get().min(64) as u8),
            memory_mib: (sysctl::<u64>(c"hw.memsize") >> 21).min(8192) as u32, // half of the Mac's
            disk_gib: 256,
            idle_secs: 60,
            // What people mount: projects, external disks, and both kinds of temporary folders.
            shares: ["/Users", "/Volumes", "/private/tmp", "/private/var/folders"]
                .map(String::from)
                .into(),
            lan: false,
            subnet: "192.168.217".into(),
            fs_timeout_ms: 1000,
            dax_mib: 0,
            kernel_args: String::new(),
            amd64: Amd64::Fex,
            home: PathBuf::new(),
        }
    }
}

impl Config {
    pub fn load() -> Result<Self> {
        let home = match std::env::var_os("COBLE_HOME") {
            Some(h) => PathBuf::from(h),
            None => {
                PathBuf::from(std::env::var_os("HOME").context("HOME is not set")?).join(".coble")
            }
        };
        fs::create_dir_all(&home)?;
        // The Docker socket in here is root on every share: keep other local users out.
        fs::set_permissions(&home, fs::Permissions::from_mode(0o700))?;
        let file = home.join("config.json");
        let mut cfg: Config = match fs::read_to_string(&file) {
            Ok(s) => serde_json::from_str(&s).with_context(|| format!("in {}", file.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Config::default(),
            Err(e) => return Err(e).context("reading config.json"),
        };
        cfg.home = home;
        cfg.check()?;
        Ok(cfg)
    }

    /// Values end up on the kernel command line and in the guest's config file.
    pub fn check(&self) -> Result<()> {
        self.octets()?;
        for share in &self.shares {
            if !share.starts_with('/') || share.contains('\n') || share == "/" {
                bail!("share {share:?} must be an absolute path below /");
            }
        }
        if self.cpus == 0 || self.memory_mib < 512 {
            bail!("the VM needs at least 1 CPU and 512 MiB");
        }
        Ok(())
    }

    pub fn octets(&self) -> Result<[u8; 3]> {
        let octets: Option<Vec<u8>> = self.subnet.split('.').map(|o| o.parse().ok()).collect();
        octets.and_then(|o| o.try_into().ok()).with_context(|| {
            format!(
                "subnet must be three octets such as 192.168.217, not {:?}",
                self.subnet
            )
        })
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.home.join(name)
    }

    /// Kernel and root image: inside the app bundle, next to a Homebrew install, or in a checkout.
    pub fn guest_dir(&self) -> Result<PathBuf> {
        let exe = std::env::current_exe()?.canonicalize()?;
        let dir = exe.parent().unwrap_or(Path::new("/"));
        let candidates = [
            dir.join("../Resources/guest"),
            dir.join("../share/coble"),
            dir.join("../../out"),
            self.path("guest"),
        ];
        let found = candidates.iter().find(|d| d.join("Image").exists());
        found
            .cloned()
            .context("guest image not found: run `make guest`")
    }
}

/// 0 if there is no such setting.
pub fn sysctl<T: Default>(name: &CStr) -> T {
    let (mut value, mut len) = (T::default(), size_of::<T>());
    // SAFETY: the kernel writes at most `len` bytes, and every caller asks for an integer.
    unsafe {
        let out = (&raw mut value).cast();
        libc::sysctlbyname(name.as_ptr(), out, &mut len, std::ptr::null_mut(), 0);
    }
    value
}

#[cfg(test)]
mod tests {
    use super::Config;

    #[test]
    fn partial_config_keeps_defaults_and_typos_are_rejected() {
        let c: Config = serde_json::from_str(r#"{"cpus": 2}"#).unwrap();
        assert_eq!((c.cpus, c.idle_secs), (2, 60));
        assert!(serde_json::from_str::<Config>(r#"{"cpu": 2}"#).is_err());
    }

    #[test]
    fn values_that_could_inject_boot_options_are_rejected() {
        let bad = |f: fn(&mut Config)| {
            let mut c = Config::default();
            f(&mut c);
            c.check().is_err()
        };
        assert!(Config::default().check().is_ok());
        assert!(bad(|c| c.subnet = "1.2.3 init=/bin/sh".into()));
        assert!(bad(|c| c.shares = vec!["/Users\nshare x - /etc".into()]));
        assert!(bad(|c| c.shares = vec!["/".into()]));
        assert!(bad(|c| c.cpus = 0));
    }
}
