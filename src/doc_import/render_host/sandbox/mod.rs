//! Confinement for every Poppler child process (render host hardening).
//!
//! Linux: Landlock filesystem rules, a seccomp denylist, rlimits, `no_new_privs` and a scrubbed
//! environment, all applied in the child between fork and exec (`linux.rs`). Anywhere else, and on
//! Linux kernels without Landlock ABI 1 or seccomp filters, `prepare` fails and nothing is spawned:
//! the render host fails closed. There is no switch that turns confinement off in a product build.
//!
//! The helper also runs `canary::run` under the same confinement before it reports the sandbox as
//! available; the canary must see every forbidden action denied (see `canary.rs`).

pub(crate) mod canary;
#[cfg(target_os = "linux")]
mod linux;

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Environment variable through which the helper tells the canary its scratch directory.
pub(crate) const CANARY_DIR_ENV: &str = "CRTALO_CANARY_DIR";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    File,
    Dir,
}

/// One path the child may touch. Anything not granted is denied (Landlock handles every
/// filesystem right the kernel knows).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Grant {
    pub path: PathBuf,
    pub kind: Kind,
    pub read: bool,
    pub write: bool,
    pub exec: bool,
    /// Optional paths (font directories, for example) are skipped when absent. A required path
    /// that is absent fails closed.
    pub required: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Limits {
    /// Address space, bytes (`RLIMIT_AS`).
    pub address_space: u64,
    /// Largest file the child may write, bytes (`RLIMIT_FSIZE`); a larger write gets SIGXFSZ.
    pub file_size: u64,
    /// CPU seconds (`RLIMIT_CPU`).
    pub cpu_seconds: u64,
    /// Open descriptors (`RLIMIT_NOFILE`).
    pub open_files: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Policy {
    pub grants: Vec<Grant>,
    pub limits: Limits,
}

/// What the kernel offers, reported as helper features.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Support {
    pub landlock_abi: u32,
}

#[cfg(target_os = "linux")]
pub(crate) type Confinement = linux::Prepared;

/// Uninhabited off Linux: `prepare` never returns one there.
#[cfg(not(target_os = "linux"))]
pub(crate) enum Confinement {}

#[cfg(not(target_os = "linux"))]
impl Confinement {
    /// Unreachable: no value of this type exists off Linux.
    pub(crate) fn install(&self) -> std::io::Result<()> {
        match *self {}
    }
}

/// Whether this kernel can confine a child. `Err` carries the reason shown to the user.
pub(crate) fn support() -> Result<Support, String> {
    platform::support()
}

/// Builds the confinement in the parent. The child only applies it (`Confinement::install`).
pub(crate) fn prepare(policy: &Policy) -> Result<Confinement, String> {
    // Test builds can simulate a missing or ineffective sandbox; product builds cannot.
    #[cfg(test)]
    if std::env::var_os("CRTALO_TEST_SANDBOX_UNAVAILABLE").is_some() {
        return Err("sandbox disabled for a test".to_owned());
    }
    #[cfg(test)]
    let noop = std::env::var_os("CRTALO_TEST_SANDBOX_NOOP").is_some();
    #[cfg(not(test))]
    let noop = false;
    platform::prepare(policy, noop)
}

/// The only environment a confined child gets: no inherited variables.
pub(crate) fn confined_env(scratch: &Path) -> Vec<(OsString, OsString)> {
    vec![
        ("PATH".into(), "/usr/bin:/bin".into()),
        ("LC_ALL".into(), "C".into()),
        ("LANG".into(), "C".into()),
        ("HOME".into(), scratch.as_os_str().to_owned()),
        ("XDG_CACHE_HOME".into(), scratch.as_os_str().to_owned()),
    ]
}

/// Read-only system paths that the dynamic loader, fontconfig and Poppler need, plus the scratch
/// directory for writes. Optional paths that do not exist on a system are skipped.
pub(crate) fn common_grants(scratch: &Path) -> Vec<Grant> {
    let read_dir = |path: &str| Grant {
        path: PathBuf::from(path),
        kind: Kind::Dir,
        read: true,
        write: false,
        exec: false,
        required: false,
    };
    let mut grants: Vec<Grant> = [
        "/usr/lib",
        "/usr/lib64",
        "/lib",
        "/lib64",
        "/usr/share/fonts",
        "/usr/share/fontconfig",
        "/usr/share/poppler",
        "/etc/fonts",
    ]
    .iter()
    .map(|p| read_dir(p))
    .collect();
    grants.push(Grant {
        path: PathBuf::from("/etc/ld.so.cache"),
        kind: Kind::File,
        read: true,
        write: false,
        exec: false,
        required: false,
    });
    // The kernel executes the ELF interpreter named in PT_INTERP, so it needs the execute right
    // even though ordinary shared libraries only need read.
    for loader in [
        "/lib64/ld-linux-x86-64.so.2",
        "/lib/ld-linux-x86-64.so.2",
        "/usr/lib/ld-linux-x86-64.so.2",
        "/lib/ld-musl-x86_64.so.1",
        "/lib/ld-linux-aarch64.so.1",
        "/lib64/ld-linux-aarch64.so.1",
        "/usr/lib/ld-linux-aarch64.so.1",
        "/lib/ld-musl-aarch64.so.1",
    ] {
        grants.push(Grant {
            path: PathBuf::from(loader),
            kind: Kind::File,
            read: true,
            write: false,
            exec: true,
            required: false,
        });
    }
    grants.push(Grant {
        path: scratch.to_path_buf(),
        kind: Kind::Dir,
        read: true,
        write: true,
        exec: false,
        required: true,
    });
    grants
}

pub(crate) fn default_limits() -> Limits {
    Limits {
        address_space: 4 << 30,
        file_size: 64 << 20,
        cpu_seconds: 90,
        open_files: 64,
    }
}

/// Policy for a Poppler tool: exec that one binary, read the optional input file, write scratch.
pub(crate) fn tool_policy(tool: &Path, scratch: &Path, input: Option<&Path>) -> Policy {
    let mut grants = common_grants(scratch);
    grants.push(Grant {
        path: tool.to_path_buf(),
        kind: Kind::File,
        read: true,
        write: false,
        exec: true,
        required: true,
    });
    if let Some(input) = input {
        grants.push(Grant {
            path: input.to_path_buf(),
            kind: Kind::File,
            read: true,
            write: false,
            exec: false,
            required: true,
        });
    }
    Policy {
        grants,
        limits: default_limits(),
    }
}

/// Policy for the canary: exec the crtalo binary itself and write scratch. It is granted nothing
/// else, so its forbidden reads, writes, sockets and execs must all be denied.
pub(crate) fn canary_policy(program: &Path, scratch: &Path) -> Policy {
    let mut grants = common_grants(scratch);
    grants.push(Grant {
        path: program.to_path_buf(),
        kind: Kind::File,
        read: true,
        write: false,
        exec: true,
        required: true,
    });
    Policy {
        grants,
        limits: default_limits(),
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use super::{Policy, Support, linux};

    pub(super) fn support() -> Result<Support, String> {
        linux::support()
    }

    pub(super) fn prepare(policy: &Policy, noop: bool) -> Result<super::Confinement, String> {
        linux::prepare(policy, noop)
    }
}

#[cfg(not(target_os = "linux"))]
mod platform {
    use super::{Policy, Support};

    pub(super) fn support() -> Result<Support, String> {
        Err(
            "Poppler confinement is only implemented on Linux; rendering stays unavailable here"
                .to_owned(),
        )
    }

    pub(super) fn prepare(_policy: &Policy, _noop: bool) -> Result<super::Confinement, String> {
        Err(
            "Poppler confinement is only implemented on Linux; rendering stays unavailable here"
                .to_owned(),
        )
    }
}
