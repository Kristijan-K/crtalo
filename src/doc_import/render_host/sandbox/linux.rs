//! Linux confinement: Landlock (filesystem), seccomp (syscall denylist), rlimits, no_new_privs.
//!
//! Everything that can be decided before `fork` is decided in `prepare` (ruleset, path fds, BPF
//! program, rlimit values). `Prepared::install` runs in the child between fork and exec and makes
//! raw system calls only: no allocation, no locks, no formatting.
//!
//! Landlock and seccomp are not a substitute for each other. Landlock limits paths; seccomp limits
//! the system call surface (sockets, tracing, io_uring, mounts). Both must be in force.

use std::ffi::CString;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use super::{Grant, Kind, Policy, Support};

// Stable Linux ABI numbers (the same on x86_64 and aarch64, which use the generic table here).
const SYS_LANDLOCK_CREATE_RULESET: libc::c_long = 444;
const SYS_LANDLOCK_ADD_RULE: libc::c_long = 445;
const SYS_LANDLOCK_RESTRICT_SELF: libc::c_long = 446;
const LANDLOCK_CREATE_RULESET_VERSION: libc::c_long = 1;
const LANDLOCK_RULE_PATH_BENEATH: libc::c_long = 1;

const PR_GET_SECCOMP: libc::c_int = 21;
const PR_SET_SECCOMP: libc::c_int = 22;
const PR_SET_NO_NEW_PRIVS: libc::c_int = 38;
const SECCOMP_MODE_FILTER: libc::c_ulong = 2;

// Landlock filesystem access rights (ABI 1 has bits 0..=12; 2 adds REFER; 3 adds TRUNCATE).
const FS_EXECUTE: u64 = 1 << 0;
const FS_WRITE_FILE: u64 = 1 << 1;
const FS_READ_FILE: u64 = 1 << 2;
const FS_READ_DIR: u64 = 1 << 3;
const FS_REMOVE_DIR: u64 = 1 << 4;
const FS_REMOVE_FILE: u64 = 1 << 5;
const FS_MAKE_DIR: u64 = 1 << 7;
const FS_MAKE_REG: u64 = 1 << 8;
const FS_ABI1: u64 = (1 << 13) - 1;
const FS_REFER: u64 = 1 << 13;
const FS_TRUNCATE: u64 = 1 << 14;

#[repr(C)]
struct RulesetAttr {
    handled_access_fs: u64,
}

/// The kernel's layout for `LANDLOCK_RULE_PATH_BENEATH` is packed.
#[repr(C, packed)]
struct PathBeneathAttr {
    allowed_access: u64,
    parent_fd: i32,
}

/// seccomp return values.
const SECCOMP_RET_KILL_PROCESS: u32 = 0x8000_0000;
const SECCOMP_RET_ALLOW: u32 = 0x7fff_0000;
const SECCOMP_RET_ERRNO: u32 = 0x0005_0000;
const SECCOMP_DATA_NR: u32 = 0;
const SECCOMP_DATA_ARCH: u32 = 4;

// Classic BPF opcodes.
const BPF_LD_W_ABS: u16 = 0x20;
const BPF_JMP_JEQ_K: u16 = 0x15;
const BPF_RET_K: u16 = 0x06;

/// Syscalls that return EPERM in a confined child. Socket creation is the network boundary;
/// the rest are escape routes around the filesystem and process boundary.
const DENIED: &[libc::c_long] = &[
    libc::SYS_socket,
    libc::SYS_socketpair,
    libc::SYS_ptrace,
    libc::SYS_process_vm_readv,
    libc::SYS_process_vm_writev,
    libc::SYS_bpf,
    libc::SYS_perf_event_open,
    libc::SYS_io_uring_setup,
    libc::SYS_io_uring_enter,
    libc::SYS_io_uring_register,
    libc::SYS_mount,
    libc::SYS_umount2,
    libc::SYS_pivot_root,
    libc::SYS_unshare,
    libc::SYS_setns,
    libc::SYS_kexec_load,
    libc::SYS_init_module,
    libc::SYS_finit_module,
    libc::SYS_delete_module,
    libc::SYS_userfaultfd,
    libc::SYS_open_by_handle_at,
    libc::SYS_keyctl,
    libc::SYS_add_key,
    libc::SYS_request_key,
];

/// `AUDIT_ARCH_*` for the seccomp architecture check. `None` where no table exists.
fn audit_arch() -> Option<u32> {
    #[cfg(target_arch = "x86_64")]
    {
        Some(0xC000_003E)
    }
    #[cfg(target_arch = "aarch64")]
    {
        Some(0xC000_00B7)
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    {
        None
    }
}

/// Landlock ABI version, or `None` when the kernel has no Landlock.
fn landlock_abi() -> Option<u32> {
    // SAFETY: the version query takes no pointers; the kernel only reads the flag argument.
    let version = unsafe {
        libc::syscall(
            SYS_LANDLOCK_CREATE_RULESET,
            0 as libc::c_long,
            0 as libc::c_long,
            LANDLOCK_CREATE_RULESET_VERSION,
        )
    };
    (version >= 0).then_some(version as u32)
}

pub(super) fn support() -> Result<Support, String> {
    let abi = landlock_abi()
        .filter(|abi| *abi >= 1)
        .ok_or("Landlock is not enabled in this kernel (needs ABI 1, Linux 5.13 or later, in the LSM list)")?;
    audit_arch().ok_or("no seccomp table for this architecture")?;
    // SAFETY: PR_GET_SECCOMP takes no pointer arguments.
    let mode = unsafe { libc::prctl(PR_GET_SECCOMP) };
    if mode < 0 {
        return Err("seccomp filters are not available in this kernel".to_owned());
    }
    Ok(Support { landlock_abi: abi })
}

fn handled_rights(abi: u32) -> u64 {
    let mut rights = FS_ABI1;
    if abi >= 2 {
        rights |= FS_REFER;
    }
    if abi >= 3 {
        rights |= FS_TRUNCATE;
    }
    rights
}

/// Rights a grant gives, shaped by what the path is: directory-only rights on a file are invalid.
fn grant_rights(grant: &Grant) -> u64 {
    let mut rights = 0;
    match grant.kind {
        Kind::File => {
            if grant.read {
                rights |= FS_READ_FILE;
            }
            if grant.write {
                rights |= FS_WRITE_FILE | FS_TRUNCATE;
            }
        }
        Kind::Dir => {
            if grant.read {
                rights |= FS_READ_FILE | FS_READ_DIR;
            }
            if grant.write {
                rights |= FS_WRITE_FILE
                    | FS_TRUNCATE
                    | FS_MAKE_REG
                    | FS_REMOVE_FILE
                    | FS_MAKE_DIR
                    | FS_REMOVE_DIR
                    | FS_READ_FILE
                    | FS_READ_DIR;
            }
        }
    }
    if grant.exec {
        rights |= FS_EXECUTE | FS_READ_FILE;
    }
    rights
}

/// Opens a path without reading it, following symlinks, as a descriptor for Landlock.
fn open_path(path: &Path) -> io::Result<OwnedFd> {
    let c_path = CString::new(path.as_os_str().as_bytes())
        .map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
    // SAFETY: `c_path` is a valid NUL-terminated string that outlives the call.
    let fd = unsafe { libc::open(c_path.as_ptr(), libc::O_PATH | libc::O_CLOEXEC) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fd` is a new descriptor that nothing else owns.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

fn seccomp_filter(arch: u32) -> Vec<libc::sock_filter> {
    fn stmt(code: u16, k: u32) -> libc::sock_filter {
        libc::sock_filter {
            code,
            jt: 0,
            jf: 0,
            k,
        }
    }
    fn jump(code: u16, k: u32, jt: u8, jf: u8) -> libc::sock_filter {
        libc::sock_filter { code, jt, jf, k }
    }
    let mut filter = vec![
        // Architecture check first: a different ABI would number syscalls differently.
        stmt(BPF_LD_W_ABS, SECCOMP_DATA_ARCH),
        jump(BPF_JMP_JEQ_K, arch, 1, 0),
        stmt(BPF_RET_K, SECCOMP_RET_KILL_PROCESS),
        stmt(BPF_LD_W_ABS, SECCOMP_DATA_NR),
    ];
    for nr in DENIED {
        // Equal: fall into the EPERM return. Not equal: skip it.
        filter.push(jump(BPF_JMP_JEQ_K, *nr as u32, 0, 1));
        filter.push(stmt(BPF_RET_K, SECCOMP_RET_ERRNO | libc::EPERM as u32));
    }
    filter.push(stmt(BPF_RET_K, SECCOMP_RET_ALLOW));
    filter
}

/// Everything `install` needs, built in the parent.
pub(crate) struct Prepared {
    ruleset: OwnedFd,
    limits: Vec<(libc::__rlimit_resource_t, libc::rlimit)>,
    filter: Vec<libc::sock_filter>,
    /// Test-only: apply the rlimits and `no_new_privs` but no filesystem or syscall rules.
    noop: bool,
}

// SAFETY-relevant: `Prepared` holds only owned descriptors and plain data, so it can move to the
// spawning thread and be shared across the pre-exec closure.
pub(crate) fn prepare(policy: &Policy, noop: bool) -> Result<Prepared, String> {
    let abi = landlock_abi()
        .filter(|abi| *abi >= 1)
        .ok_or("Landlock is not enabled in this kernel")?;
    let arch = audit_arch().ok_or("no seccomp table for this architecture")?;
    let handled = handled_rights(abi);
    let attr = RulesetAttr {
        handled_access_fs: handled,
    };
    // SAFETY: `attr` is a live, correctly sized struct for the duration of the call.
    let raw = unsafe {
        libc::syscall(
            SYS_LANDLOCK_CREATE_RULESET,
            &attr as *const RulesetAttr as libc::c_long,
            std::mem::size_of::<RulesetAttr>() as libc::c_long,
            0 as libc::c_long,
        )
    };
    if raw < 0 {
        return Err(format!(
            "cannot create Landlock ruleset: {}",
            io::Error::last_os_error()
        ));
    }
    // SAFETY: `raw` is a new descriptor returned by the kernel for this function only.
    let ruleset = unsafe { OwnedFd::from_raw_fd(raw as libc::c_int) };

    for grant in &policy.grants {
        let access = grant_rights(grant) & handled;
        if access == 0 {
            return Err(format!(
                "grant for {} allows no right this kernel can restrict",
                grant.path.display()
            ));
        }
        let fd = match open_path(&grant.path) {
            Ok(fd) => fd,
            Err(e) if !grant.required && e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => {
                return Err(format!(
                    "cannot open {} for confinement: {e}",
                    grant.path.display()
                ));
            }
        };
        let rule = PathBeneathAttr {
            allowed_access: access,
            parent_fd: fd.as_raw_fd(),
        };
        // SAFETY: `rule` is packed as the kernel expects and lives for the call; both descriptors
        // are open.
        let added = unsafe {
            libc::syscall(
                SYS_LANDLOCK_ADD_RULE,
                ruleset.as_raw_fd() as libc::c_long,
                LANDLOCK_RULE_PATH_BENEATH,
                &rule as *const PathBeneathAttr as libc::c_long,
                0 as libc::c_long,
            )
        };
        if added != 0 {
            return Err(format!(
                "cannot add Landlock rule for {}: {}",
                grant.path.display(),
                io::Error::last_os_error()
            ));
        }
    }

    let limit = |value: u64| libc::rlimit {
        rlim_cur: value,
        rlim_max: value,
    };
    let l = policy.limits;
    Ok(Prepared {
        ruleset,
        limits: vec![
            (libc::RLIMIT_AS, limit(l.address_space)),
            (libc::RLIMIT_FSIZE, limit(l.file_size)),
            (libc::RLIMIT_CPU, limit(l.cpu_seconds)),
            (libc::RLIMIT_NOFILE, limit(l.open_files)),
            (libc::RLIMIT_CORE, limit(0)),
        ],
        filter: seccomp_filter(arch),
        noop,
    })
}

impl Prepared {
    /// Child side, between fork and exec. Raw system calls only.
    pub(crate) fn install(&self) -> io::Result<()> {
        // SAFETY: each call takes integers or pointers to fields of `self`, which outlive the call
        // in the forked child. None of them allocate.
        unsafe {
            if libc::prctl(
                PR_SET_NO_NEW_PRIVS,
                1 as libc::c_ulong,
                0 as libc::c_ulong,
                0 as libc::c_ulong,
                0 as libc::c_ulong,
            ) != 0
            {
                return Err(io::Error::last_os_error());
            }
            for (resource, limit) in &self.limits {
                if libc::setrlimit(*resource, limit) != 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            if self.noop {
                return Ok(());
            }
            if libc::syscall(
                SYS_LANDLOCK_RESTRICT_SELF,
                self.ruleset.as_raw_fd() as libc::c_long,
                0 as libc::c_long,
            ) != 0
            {
                return Err(io::Error::last_os_error());
            }
            let program = libc::sock_fprog {
                len: self.filter.len() as libc::c_ushort,
                filter: self.filter.as_ptr() as *mut libc::sock_filter,
            };
            if libc::prctl(
                PR_SET_SECCOMP,
                SECCOMP_MODE_FILTER,
                &program as *const libc::sock_fprog as libc::c_ulong,
                0 as libc::c_ulong,
                0 as libc::c_ulong,
            ) != 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(())
    }
}
