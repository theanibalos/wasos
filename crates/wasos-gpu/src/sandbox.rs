//! Confinamiento en kernel Linux para el proceso auxiliar `--gpu-child` (`GP08`).
//!
//! El subproceso GPU necesita hablar con los controladores Vulkan (`/dev/dri/renderD*`,
//! `/dev/nvidia*`) y cargar bibliotecas dinámicas del sistema, por lo que no puede usar
//! el mismo filtro `seccomp` minimalista que `wasos-abi-child`. En su lugar aplica defensa
//! en profundidad compatible con Mesa RADV, NVIDIA propietario y lavapipe:
//!
//! 1. `PR_SET_PDEATHSIG(SIGKILL)`, `PR_SET_DUMPABLE(0)`, `RLIMIT_CORE(0)` y `close_range`.
//! 2. Namespace de red y montaje aislados (`unshare(CLONE_NEWUSER | CLONE_NEWNET | CLONE_NEWNS)`
//!    con mapeo UID/GID) y `/dev/shm` privado (`tmpfs` `64 MiB`, `nosuid,nodev,noexec`).
//! 3. `PR_SET_NO_NEW_PRIVS(1)`.
//! 4. Lista blanca de sistema de archivos mediante Landlock (solo libs/ICD, `/sys`, `/proc/self`,
//!    nodos `/dev/dri` + `/dev/nvidia*` y `/dev/shm` privado; bloquea `/etc/passwd`, `/home`, `/tmp`, etc.).
//! 5. Filtro `seccomp-bpf` (`TSYNC`) en modo **allowlist** por defecto (`EPERM` para cualquier
//!    syscall fuera de la lista legítima de glibc/Vulkan y cualquier dominio de socket distinto
//!    de `AF_UNIX`/`AF_NETLINK`).

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct GpuChildConfinement {
    pub(crate) pdeathsig_set: bool,
    pub(crate) core_disabled: bool,
    pub(crate) netns_isolated: bool,
    pub(crate) shm_isolated: bool,
    pub(crate) landlock_applied: bool,
    pub(crate) seccomp_applied: bool,
    pub(crate) no_new_privs: bool,
    pub(crate) dumpable_disabled: bool,
}

impl GpuChildConfinement {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    pub(crate) fn is_strictly_confined(self) -> bool {
        self.pdeathsig_set
            && self.core_disabled
            && self.netns_isolated
            && self.shm_isolated
            && self.landlock_applied
            && self.seccomp_applied
            && self.no_new_privs
            && self.dumpable_disabled
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub(crate) fn harden_gpu_child(keep_shm_fd: bool, keep_upload_fd: bool) -> GpuChildConfinement {
    use std::ffi::CString;
    use std::fs;

    const AUDIT_ARCH_X86_64: u32 = 0xC000_003E;

    // Landlock (Linux 5.13+, ABI 1..=11).
    const SYS_LANDLOCK_CREATE_RULESET: libc::c_long = 444;
    const SYS_LANDLOCK_ADD_RULE: libc::c_long = 445;
    const SYS_LANDLOCK_RESTRICT_SELF: libc::c_long = 446;
    const LANDLOCK_CREATE_RULESET_VERSION: u32 = 1 << 0;
    const LANDLOCK_RULE_PATH_BENEATH: u32 = 1;

    const LANDLOCK_ACCESS_FS_EXECUTE: u64 = 1 << 0;
    const LANDLOCK_ACCESS_FS_WRITE_FILE: u64 = 1 << 1;
    const LANDLOCK_ACCESS_FS_READ_FILE: u64 = 1 << 2;
    const LANDLOCK_ACCESS_FS_READ_DIR: u64 = 1 << 3;
    const LANDLOCK_ACCESS_FS_REMOVE_DIR: u64 = 1 << 4;
    const LANDLOCK_ACCESS_FS_REMOVE_FILE: u64 = 1 << 5;
    const LANDLOCK_ACCESS_FS_MAKE_CHAR: u64 = 1 << 6;
    const LANDLOCK_ACCESS_FS_MAKE_DIR: u64 = 1 << 7;
    const LANDLOCK_ACCESS_FS_MAKE_REG: u64 = 1 << 8;
    const LANDLOCK_ACCESS_FS_MAKE_SOCK: u64 = 1 << 9;
    const LANDLOCK_ACCESS_FS_MAKE_FIFO: u64 = 1 << 10;
    const LANDLOCK_ACCESS_FS_MAKE_BLOCK: u64 = 1 << 11;
    const LANDLOCK_ACCESS_FS_MAKE_SYM: u64 = 1 << 12;
    const LANDLOCK_ACCESS_FS_REFER: u64 = 1 << 13;
    const LANDLOCK_ACCESS_FS_TRUNCATE: u64 = 1 << 14;

    const ABI1_FS_RIGHTS: u64 = LANDLOCK_ACCESS_FS_EXECUTE
        | LANDLOCK_ACCESS_FS_WRITE_FILE
        | LANDLOCK_ACCESS_FS_READ_FILE
        | LANDLOCK_ACCESS_FS_READ_DIR
        | LANDLOCK_ACCESS_FS_REMOVE_DIR
        | LANDLOCK_ACCESS_FS_REMOVE_FILE
        | LANDLOCK_ACCESS_FS_MAKE_CHAR
        | LANDLOCK_ACCESS_FS_MAKE_DIR
        | LANDLOCK_ACCESS_FS_MAKE_REG
        | LANDLOCK_ACCESS_FS_MAKE_SOCK
        | LANDLOCK_ACCESS_FS_MAKE_FIFO
        | LANDLOCK_ACCESS_FS_MAKE_BLOCK
        | LANDLOCK_ACCESS_FS_MAKE_SYM;

    #[repr(C)]
    struct LandlockRulesetAttr {
        handled_access_fs: u64,
    }

    #[repr(C, packed)]
    struct LandlockPathBeneathAttr {
        allowed_access: u64,
        parent_fd: i32,
    }

    const fn bpf_stmt(code: u32, k: u32) -> libc::sock_filter {
        libc::sock_filter {
            code: code as u16,
            jt: 0,
            jf: 0,
            k,
        }
    }

    const fn bpf_jump(code: u32, k: u32, jt: u8, jf: u8) -> libc::sock_filter {
        libc::sock_filter {
            code: code as u16,
            jt,
            jf,
            k,
        }
    }

    fn setup_user_net_mnt_ns() -> (bool, bool) {
        let uid = unsafe { libc::geteuid() };
        let gid = unsafe { libc::getegid() };
        if unsafe { libc::unshare(libc::CLONE_NEWUSER | libc::CLONE_NEWNET | libc::CLONE_NEWNS) }
            != 0
        {
            return (false, false);
        }
        // Negar setgroups antes de escribir gid_map (exigido por el kernel para usuarios no root).
        let _ = fs::write("/proc/self/setgroups", b"deny\n");
        let uid_map = format!("{uid} {uid} 1\n");
        let gid_map = format!("{gid} {gid} 1\n");
        if fs::write("/proc/self/uid_map", uid_map.as_bytes()).is_err() {
            return (false, false);
        }
        if fs::write("/proc/self/gid_map", gid_map.as_bytes()).is_err() {
            return (false, false);
        }
        // Aislar propagación de montajes antes de montar un /dev/shm privado y acotado.
        if unsafe {
            libc::mount(
                std::ptr::null(),
                c"/".as_ptr(),
                std::ptr::null(),
                libc::MS_REC | libc::MS_PRIVATE,
                std::ptr::null(),
            )
        } != 0
        {
            return (true, false);
        }
        let shm_mounted = unsafe {
            libc::mount(
                c"tmpfs".as_ptr(),
                c"/dev/shm".as_ptr(),
                c"tmpfs".as_ptr(),
                libc::MS_NOSUID | libc::MS_NODEV | libc::MS_NOEXEC,
                c"size=64m,mode=1777".as_ptr().cast(),
            )
        } == 0;
        (true, shm_mounted)
    }

    fn add_landlock_path(ruleset_fd: i32, path: &str, access: u64, handled: u64) {
        let Ok(cpath) = CString::new(path) else {
            return;
        };
        let fd = unsafe { libc::open(cpath.as_ptr(), libc::O_PATH | libc::O_CLOEXEC) };
        if fd < 0 {
            return;
        }
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        if unsafe { libc::fstat(fd, &mut st) } == 0 {
            let is_dir = (st.st_mode & libc::S_IFMT) == libc::S_IFDIR;
            let mut effective = access & handled;
            if !is_dir {
                // El kernel devuelve EINVAL si se pasan permisos de directorio para un archivo.
                effective &= LANDLOCK_ACCESS_FS_EXECUTE
                    | LANDLOCK_ACCESS_FS_WRITE_FILE
                    | LANDLOCK_ACCESS_FS_READ_FILE
                    | LANDLOCK_ACCESS_FS_TRUNCATE;
            }
            if effective != 0 {
                let attr = LandlockPathBeneathAttr {
                    allowed_access: effective,
                    parent_fd: fd,
                };
                let _ = unsafe {
                    libc::syscall(
                        SYS_LANDLOCK_ADD_RULE,
                        ruleset_fd,
                        LANDLOCK_RULE_PATH_BENEATH,
                        &attr as *const LandlockPathBeneathAttr,
                        0u32,
                    )
                };
            }
        }
        unsafe {
            libc::close(fd);
        }
    }

    fn install_landlock() -> bool {
        let abi = unsafe {
            libc::syscall(
                SYS_LANDLOCK_CREATE_RULESET,
                std::ptr::null::<LandlockRulesetAttr>(),
                0usize,
                LANDLOCK_CREATE_RULESET_VERSION,
            )
        };
        if abi < 1 {
            return false;
        }
        // No incluimos IOCTL_DEV (ABI 5+) para no bloquear ioctl() sobre nodos DRM/NVIDIA.
        let mut handled = ABI1_FS_RIGHTS;
        if abi >= 2 {
            handled |= LANDLOCK_ACCESS_FS_REFER;
        }
        if abi >= 3 {
            handled |= LANDLOCK_ACCESS_FS_TRUNCATE;
        }
        let attr = LandlockRulesetAttr {
            handled_access_fs: handled,
        };
        let ruleset_fd = unsafe {
            libc::syscall(
                SYS_LANDLOCK_CREATE_RULESET,
                &attr as *const LandlockRulesetAttr,
                std::mem::size_of::<LandlockRulesetAttr>(),
                0u32,
            )
        } as i32;
        if ruleset_fd < 0 {
            return false;
        }

        let rx_access =
            LANDLOCK_ACCESS_FS_EXECUTE | LANDLOCK_ACCESS_FS_READ_FILE | LANDLOCK_ACCESS_FS_READ_DIR;
        for p in [
            "/usr",
            "/lib",
            "/lib64",
            "/etc/ld.so.cache",
            "/etc/ld.so.conf",
            "/etc/ld.so.conf.d",
            "/etc/vulkan",
            "/etc/glvnd",
            "/etc/egl",
            "/etc/nvidia",
        ] {
            add_landlock_path(ruleset_fd, p, rx_access, handled);
        }

        let ro_access = LANDLOCK_ACCESS_FS_READ_FILE | LANDLOCK_ACCESS_FS_READ_DIR;
        for p in [
            "/sys/devices",
            "/sys/class",
            "/sys/bus/pci",
            "/sys/dev",
            "/proc/self",
            "/proc/cpuinfo",
            "/proc/meminfo",
            "/proc/filesystems",
            "/proc/modules",
            "/proc/driver/nvidia",
            "/etc/drirc",
            "/etc/lsb-release",
            "/etc/os-release",
        ] {
            add_landlock_path(ruleset_fd, p, ro_access, handled);
        }

        // Solo nodos de dispositivo GPU/DRM y utilidades básicas; sin escritura en /home ni /tmp.
        let dev_rw = LANDLOCK_ACCESS_FS_READ_FILE
            | LANDLOCK_ACCESS_FS_WRITE_FILE
            | LANDLOCK_ACCESS_FS_READ_DIR
            | LANDLOCK_ACCESS_FS_TRUNCATE;
        for p in [
            "/dev/dri",
            "/dev/nvidia0",
            "/dev/nvidia1",
            "/dev/nvidia2",
            "/dev/nvidia3",
            "/dev/nvidiactl",
            "/dev/nvidia-modeset",
            "/dev/nvidia-uvm",
            "/dev/nvidia-uvm-tools",
            "/dev/nvidia-caps",
            "/dev/null",
            "/dev/zero",
            "/dev/urandom",
            "/dev/random",
        ] {
            add_landlock_path(ruleset_fd, p, dev_rw, handled);
        }
        // /dev/shm ya es un tmpfs privado de 64 MiB (CLONE_NEWNS); permitir crear/borrar
        // buffers shm propios del driver sin exponer /dev/shm del host.
        add_landlock_path(
            ruleset_fd,
            "/dev/shm",
            dev_rw | LANDLOCK_ACCESS_FS_MAKE_REG | LANDLOCK_ACCESS_FS_REMOVE_FILE,
            handled,
        );

        let ret = unsafe { libc::syscall(SYS_LANDLOCK_RESTRICT_SELF, ruleset_fd, 0u32) };
        unsafe {
            libc::close(ruleset_fd);
        }
        ret == 0
    }

    fn install_seccomp() -> bool {
        // Allowlist estricta ordenada con hot-path primero para mínimo coste por syscall.
        // Cualquier syscall no listada (incluyendo futuras syscalls del kernel) devuelve EPERM.
        const ALLOWED_SYSCALLS: &[libc::c_long] = &[
            // Hot path de render/compute/IPC.
            libc::SYS_ioctl,
            libc::SYS_futex,
            libc::SYS_read,
            libc::SYS_write,
            libc::SYS_pread64,
            libc::SYS_pwrite64,
            libc::SYS_poll,
            libc::SYS_ppoll,
            libc::SYS_epoll_wait,
            libc::SYS_epoll_pwait,
            libc::SYS_clock_gettime,
            libc::SYS_gettimeofday,
            libc::SYS_sched_yield,
            libc::SYS_mmap,
            libc::SYS_munmap,
            libc::SYS_mprotect,
            libc::SYS_mremap,
            libc::SYS_madvise,
            libc::SYS_brk,
            libc::SYS_recvmsg,
            libc::SYS_sendmsg,
            libc::SYS_recvfrom,
            libc::SYS_sendto,
            // FS / FD / DRM / memfd (acotado por Landlock y /dev/shm privado).
            libc::SYS_openat,
            libc::SYS_open,
            libc::SYS_close,
            libc::SYS_close_range,
            libc::SYS_fstat,
            libc::SYS_newfstatat,
            libc::SYS_stat,
            libc::SYS_lstat,
            libc::SYS_statx,
            libc::SYS_lseek,
            libc::SYS_fcntl,
            libc::SYS_dup,
            libc::SYS_dup2,
            libc::SYS_dup3,
            libc::SYS_pipe,
            libc::SYS_pipe2,
            libc::SYS_eventfd,
            libc::SYS_eventfd2,
            libc::SYS_memfd_create,
            libc::SYS_ftruncate,
            libc::SYS_fallocate,
            libc::SYS_fsync,
            libc::SYS_fdatasync,
            libc::SYS_access,
            libc::SYS_faccessat,
            libc::SYS_faccessat2,
            libc::SYS_readlink,
            libc::SYS_readlinkat,
            libc::SYS_getdents64,
            libc::SYS_getcwd,
            libc::SYS_unlink,
            libc::SYS_unlinkat,
            libc::SYS_mkdir,
            libc::SYS_mkdirat,
            libc::SYS_rmdir,
            libc::SYS_rename,
            libc::SYS_renameat,
            libc::SYS_renameat2,
            libc::SYS_fchmod,
            libc::SYS_chmod,
            libc::SYS_readv,
            libc::SYS_writev,
            libc::SYS_flock,
            libc::SYS_statfs,
            libc::SYS_fstatfs,
            libc::SYS_sync_file_range,
            libc::SYS_umask,
            libc::SYS_sendfile,
            libc::SYS_copy_file_range,
            // Sockets no IP (dominios filtrados explícitamente en SYS_socket).
            libc::SYS_socketpair,
            libc::SYS_connect,
            libc::SYS_bind,
            libc::SYS_getsockname,
            libc::SYS_getpeername,
            libc::SYS_setsockopt,
            libc::SYS_getsockopt,
            libc::SYS_shutdown,
            // Sondeo y temporizadores.
            libc::SYS_epoll_create1,
            libc::SYS_epoll_ctl,
            libc::SYS_select,
            libc::SYS_pselect6,
            libc::SYS_timerfd_create,
            libc::SYS_timerfd_settime,
            libc::SYS_timerfd_gettime,
            libc::SYS_nanosleep,
            libc::SYS_clock_nanosleep,
            libc::SYS_clock_getres,
            // Hilos, señales, metadatos de proceso y helpers de Mesa/NVIDIA.
            libc::SYS_clone,
            libc::SYS_clone3,
            libc::SYS_exit,
            libc::SYS_exit_group,
            libc::SYS_set_tid_address,
            libc::SYS_set_robust_list,
            libc::SYS_get_robust_list,
            libc::SYS_rseq,
            libc::SYS_rt_sigaction,
            libc::SYS_rt_sigprocmask,
            libc::SYS_rt_sigreturn,
            libc::SYS_sigaltstack,
            libc::SYS_tgkill,
            libc::SYS_tkill,
            libc::SYS_kill,
            libc::SYS_getpid,
            libc::SYS_gettid,
            libc::SYS_getppid,
            libc::SYS_getuid,
            libc::SYS_geteuid,
            libc::SYS_getgid,
            libc::SYS_getegid,
            libc::SYS_getgroups,
            libc::SYS_prctl,
            libc::SYS_arch_prctl,
            libc::SYS_sched_getaffinity,
            libc::SYS_sched_setaffinity,
            libc::SYS_sched_getparam,
            libc::SYS_sched_setparam,
            libc::SYS_sched_getscheduler,
            libc::SYS_sched_setscheduler,
            libc::SYS_sched_get_priority_min,
            libc::SYS_sched_get_priority_max,
            libc::SYS_setpriority,
            libc::SYS_getpriority,
            libc::SYS_getrlimit,
            libc::SYS_prlimit64,
            libc::SYS_getrusage,
            libc::SYS_getrandom,
            libc::SYS_uname,
            libc::SYS_sysinfo,
            libc::SYS_mlock,
            libc::SYS_munlock,
            libc::SYS_msync,
            libc::SYS_mincore,
            libc::SYS_kcmp,
            libc::SYS_membarrier,
            libc::SYS_restart_syscall,
        ];
        const ALLOWED_SOCKET_DOMAINS: &[u32] = &[libc::AF_UNIX as u32, libc::AF_NETLINK as u32];
        const _: () = assert!(ALLOWED_SYSCALLS.len() < 240);

        let mut filter =
            Vec::with_capacity(12 + ALLOWED_SYSCALLS.len() + ALLOWED_SOCKET_DOMAINS.len());
        // Verificar arquitectura x86_64.
        filter.push(bpf_stmt(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 4));
        filter.push(bpf_jump(
            libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K,
            AUDIT_ARCH_X86_64,
            1,
            0,
        ));
        filter.push(bpf_stmt(
            libc::BPF_RET | libc::BPF_K,
            libc::SECCOMP_RET_KILL_PROCESS,
        ));

        // Cargar número de syscall (offset 0).
        filter.push(bpf_stmt(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0));

        // Bloquear ABI x32 (__X32_SYSCALL_BIT = 0x4000_0000) para impedir evasión.
        const X32_SYSCALL_BIT: u32 = 0x4000_0000;
        filter.push(bpf_jump(
            libc::BPF_JMP | libc::BPF_JGE | libc::BPF_K,
            X32_SYSCALL_BIT,
            0,
            1,
        ));
        filter.push(bpf_stmt(
            libc::BPF_RET | libc::BPF_K,
            libc::SECCOMP_RET_ERRNO | (libc::EPERM as u32),
        ));

        // Si es SYS_socket, permitir solo AF_UNIX y AF_NETLINK (args[0], offset 16 en LE).
        let sock_check_len = (1 + ALLOWED_SOCKET_DOMAINS.len() + 2) as u8;
        filter.push(bpf_jump(
            libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K,
            libc::SYS_socket as u32,
            0,
            sock_check_len,
        ));
        filter.push(bpf_stmt(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 16));
        for (i, &dom) in ALLOWED_SOCKET_DOMAINS.iter().enumerate() {
            let skip_to_allow = (ALLOWED_SOCKET_DOMAINS.len() - i) as u8;
            filter.push(bpf_jump(
                libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K,
                dom,
                skip_to_allow,
                0,
            ));
        }
        filter.push(bpf_stmt(
            libc::BPF_RET | libc::BPF_K,
            libc::SECCOMP_RET_ERRNO | (libc::EPERM as u32),
        ));
        filter.push(bpf_stmt(
            libc::BPF_RET | libc::BPF_K,
            libc::SECCOMP_RET_ALLOW,
        ));

        // Allowlist por defecto: permitir solo syscalls listadas; resto -> EPERM.
        let count = ALLOWED_SYSCALLS.len();
        for (i, &nr) in ALLOWED_SYSCALLS.iter().enumerate() {
            let skip_to_allow = (count - i) as u8;
            filter.push(bpf_jump(
                libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K,
                nr as u32,
                skip_to_allow,
                0,
            ));
        }
        filter.push(bpf_stmt(
            libc::BPF_RET | libc::BPF_K,
            libc::SECCOMP_RET_ERRNO | (libc::EPERM as u32),
        ));
        filter.push(bpf_stmt(
            libc::BPF_RET | libc::BPF_K,
            libc::SECCOMP_RET_ALLOW,
        ));

        let prog = libc::sock_fprog {
            len: filter.len() as u16,
            filter: filter.as_mut_ptr(),
        };
        let ret = unsafe {
            libc::syscall(
                libc::SYS_seccomp,
                libc::SECCOMP_SET_MODE_FILTER,
                libc::SECCOMP_FILTER_FLAG_TSYNC,
                &prog,
            )
        };
        ret == 0
    }

    let mut status = GpuChildConfinement::default();
    unsafe {
        status.pdeathsig_set = libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) == 0;
        let core_zero = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        status.core_disabled = libc::setrlimit(libc::RLIMIT_CORE, &core_zero) == 0;
        let first_close = if keep_upload_fd {
            (crate::process::GPU_UPLOAD_SHM_FD + 1) as usize
        } else if keep_shm_fd {
            (crate::process::GPU_SHM_FD + 1) as usize
        } else {
            3usize
        };
        let _ = libc::syscall(
            libc::SYS_close_range,
            first_close,
            u32::MAX as usize,
            0usize,
        );
    }

    // `setup_user_net_mnt_ns()` debe ejecutarse antes de `PR_SET_DUMPABLE(0)` para poder
    // escribir `/proc/self/{setgroups,uid_map,gid_map}` y montar el `/dev/shm` privado.
    let (netns_ok, shm_ok) = setup_user_net_mnt_ns();
    status.netns_isolated = netns_ok;
    status.shm_isolated = shm_ok;
    status.dumpable_disabled = unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) } == 0;
    status.no_new_privs = unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) } == 0;
    if status.no_new_privs {
        status.landlock_applied = install_landlock();
        status.seccomp_applied = install_seccomp();
    }
    status
}

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
pub(crate) fn harden_gpu_child(keep_shm_fd: bool, keep_upload_fd: bool) -> GpuChildConfinement {
    let mut status = GpuChildConfinement::default();
    #[cfg(target_os = "linux")]
    unsafe {
        let _ = libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0);
        status.dumpable_disabled = libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) == 0;
        status.no_new_privs = libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) == 0;
        let core_zero = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        let _ = libc::setrlimit(libc::RLIMIT_CORE, &core_zero);
        let first_close = if keep_upload_fd {
            (crate::process::GPU_UPLOAD_SHM_FD + 1) as usize
        } else if keep_shm_fd {
            (crate::process::GPU_SHM_FD + 1) as usize
        } else {
            3usize
        };
        let _ = libc::syscall(
            libc::SYS_close_range,
            first_close,
            u32::MAX as usize,
            0usize,
        );
    }
    #[cfg(not(target_os = "linux"))]
    let _ = (keep_shm_fd, keep_upload_fd);
    status
}

#[cfg(all(test, target_os = "linux", target_arch = "x86_64"))]
mod tests {
    use super::harden_gpu_child;
    use std::ffi::CString;
    use std::fs;
    use std::io;

    #[test]
    fn gpu_child_confinement_blocks_net_exec_and_etc_passwd() {
        let parent_netns = fs::read_link("/proc/self/ns/net").expect("leer netns del padre");
        let host_pid = unsafe { libc::getpid() };
        let sentinel_path = format!("/dev/shm/wasos-gpu-sentinel-{host_pid}");
        let private_path = format!("/dev/shm/wasos-gpu-private-{host_pid}");
        fs::write(&sentinel_path, b"host-secret-shm").expect("crear centinela en /dev/shm host");
        let _ = fs::remove_file(&private_path);

        let mut pipe_fds = [0i32; 2];
        assert_eq!(unsafe { libc::pipe(pipe_fds.as_mut_ptr()) }, 0);
        let pid = unsafe { libc::fork() };
        assert!(pid >= 0, "fork falló: {}", io::Error::last_os_error());

        if pid == 0 {
            unsafe { libc::close(pipe_fds[0]) };
            let report_fd = pipe_fds[1];
            // Duplicar report_fd a stdout para que close_range(3..) no lo cierre.
            if report_fd != libc::STDOUT_FILENO {
                let _ = unsafe { libc::dup2(report_fd, libc::STDOUT_FILENO) };
                unsafe { libc::close(report_fd) };
            }
            let conf = harden_gpu_child(false, false);

            let child_netns = fs::read_link("/proc/self/ns/net").ok();
            let netns_diff = child_netns.as_ref().is_some_and(|n| n != &parent_netns);

            let status = fs::read_to_string("/proc/self/status").unwrap_or_default();
            let seccomp_2 = status.lines().any(|l| l.trim() == "Seccomp:\t2");
            let nnp_1 = status.lines().any(|l| l.trim() == "NoNewPrivs:\t1");

            let errno_of = |ret: libc::c_long| -> i32 {
                if ret < 0 {
                    io::Error::last_os_error().raw_os_error().unwrap_or(0)
                } else {
                    0
                }
            };

            let sentinel_c = CString::new(sentinel_path.as_str()).unwrap();
            let sentinel_fd = unsafe { libc::open(sentinel_c.as_ptr(), libc::O_RDONLY) };
            let sentinel_err = if sentinel_fd < 0 {
                io::Error::last_os_error().raw_os_error().unwrap_or(0)
            } else {
                unsafe { libc::close(sentinel_fd) };
                0
            };

            let private_ok = fs::write(&private_path, b"private-ok").is_ok()
                && fs::read(&private_path).ok().as_deref() == Some(b"private-ok".as_slice());

            let inet_fd = unsafe { libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0) };
            let inet_err = if inet_fd < 0 {
                io::Error::last_os_error().raw_os_error().unwrap_or(0)
            } else {
                unsafe { libc::close(inet_fd) };
                0
            };

            let inet6_fd = unsafe { libc::socket(libc::AF_INET6, libc::SOCK_STREAM, 0) };
            let inet6_err = if inet6_fd < 0 {
                io::Error::last_os_error().raw_os_error().unwrap_or(0)
            } else {
                unsafe { libc::close(inet6_fd) };
                0
            };

            let vsock_fd = unsafe { libc::socket(libc::AF_VSOCK, libc::SOCK_STREAM, 0) };
            let vsock_err = if vsock_fd < 0 {
                io::Error::last_os_error().raw_os_error().unwrap_or(0)
            } else {
                unsafe { libc::close(vsock_fd) };
                0
            };

            let cmd = CString::new("/bin/true").unwrap();
            let argv = [cmd.as_ptr(), std::ptr::null()];
            let envp = [std::ptr::null()];
            let exec_err =
                errno_of(unsafe { libc::execve(cmd.as_ptr(), argv.as_ptr(), envp.as_ptr()) as _ });

            let passwd = CString::new("/etc/passwd").unwrap();
            let passwd_fd = unsafe { libc::open(passwd.as_ptr(), libc::O_RDONLY) };
            let passwd_err = if passwd_fd < 0 {
                io::Error::last_os_error().raw_os_error().unwrap_or(0)
            } else {
                unsafe { libc::close(passwd_fd) };
                0
            };

            let devnull = CString::new("/dev/null").unwrap();
            let devnull_fd = unsafe { libc::open(devnull.as_ptr(), libc::O_RDWR) };
            let devnull_ok = devnull_fd >= 0;
            if devnull_fd >= 0 {
                unsafe { libc::close(devnull_fd) };
            }

            let x32_err = errno_of(unsafe { libc::syscall(0x4000_0000 | libc::SYS_getpid) });
            let bpf_err = errno_of(unsafe { libc::syscall(libc::SYS_bpf, 0, 0, 0) });
            let uring_err = errno_of(unsafe { libc::syscall(libc::SYS_io_uring_setup, 1, 0) });
            let uffd_err = errno_of(unsafe { libc::syscall(libc::SYS_userfaultfd, 0) });
            let keyctl_err = errno_of(unsafe { libc::syscall(libc::SYS_keyctl, 0) });
            let mount_err = errno_of(unsafe { libc::syscall(libc::SYS_mount, 0, 0, 0, 0, 0) });
            let unshare_err = errno_of(unsafe { libc::syscall(libc::SYS_unshare, 0) });
            let pidfd_getfd_err =
                errno_of(unsafe { libc::syscall(libc::SYS_pidfd_getfd, -1, 0, 0) });
            let acct_err = errno_of(unsafe { libc::syscall(libc::SYS_acct, 0) });

            let line = format!(
                "strict={} pdeath={} core0={} nnp={} seccomp={} landlock={} netns={} shm={} netns_diff={} seccomp_2={} nnp_1={} sentinel={} private_ok={} inet={} inet6={} vsock={} exec={} x32={} bpf={} uring={} uffd={} keyctl={} mount={} unshare={} pidfd_getfd={} acct={} passwd={} devnull={}\n",
                conf.is_strictly_confined() as u8,
                conf.pdeathsig_set as u8,
                conf.core_disabled as u8,
                conf.no_new_privs as u8,
                conf.seccomp_applied as u8,
                conf.landlock_applied as u8,
                conf.netns_isolated as u8,
                conf.shm_isolated as u8,
                netns_diff as u8,
                seccomp_2 as u8,
                nnp_1 as u8,
                sentinel_err,
                private_ok as u8,
                inet_err,
                inet6_err,
                vsock_err,
                exec_err,
                x32_err,
                bpf_err,
                uring_err,
                uffd_err,
                keyctl_err,
                mount_err,
                unshare_err,
                pidfd_getfd_err,
                acct_err,
                passwd_err,
                devnull_ok as u8,
            );
            let bytes = line.as_bytes();
            let _ = unsafe { libc::write(libc::STDOUT_FILENO, bytes.as_ptr().cast(), bytes.len()) };
            unsafe { libc::_exit(0) };
        }

        unsafe { libc::close(pipe_fds[1]) };
        let mut buf = [0u8; 768];
        let mut total = 0usize;
        loop {
            let n = unsafe {
                libc::read(
                    pipe_fds[0],
                    buf[total..].as_mut_ptr().cast(),
                    buf.len() - total,
                )
            };
            if n <= 0 {
                break;
            }
            total += n as usize;
            if total == buf.len() {
                break;
            }
        }
        unsafe { libc::close(pipe_fds[0]) };

        let mut wstatus = 0i32;
        let wait_ret = unsafe { libc::waitpid(pid, &mut wstatus, 0) };
        let private_leaked = std::path::Path::new(&private_path).exists();
        let _ = fs::remove_file(&sentinel_path);
        let _ = fs::remove_file(&private_path);

        assert_eq!(wait_ret, pid);
        assert!(!private_leaked, "archivo shm privado se filtró al host");
        assert!(
            libc::WIFEXITED(wstatus) && libc::WEXITSTATUS(wstatus) == 0,
            "wstatus={wstatus:#x} report={:?}",
            std::str::from_utf8(&buf[..total])
        );

        let report = std::str::from_utf8(&buf[..total]).expect("utf8 valido");
        let eperm = libc::EPERM;
        assert!(
            report.contains("strict=1"),
            "confinamiento incompleto: {report}"
        );
        assert!(report.contains("pdeath=1"), "report={report}");
        assert!(report.contains("core0=1"), "report={report}");
        assert!(report.contains("nnp=1"), "report={report}");
        assert!(report.contains("nnp_1=1"), "report={report}");
        assert!(report.contains("seccomp=1"), "report={report}");
        assert!(report.contains("seccomp_2=1"), "report={report}");
        assert!(report.contains("shm=1"), "/dev/shm no aislado: {report}");
        assert!(
            report.contains(&format!("sentinel={}", libc::ENOENT)),
            "centinela /dev/shm del host visible: {report}"
        );
        assert!(
            report.contains("private_ok=1"),
            "/dev/shm privado no utilizable: {report}"
        );
        for field in [
            "inet",
            "inet6",
            "vsock",
            "exec",
            "x32",
            "bpf",
            "uring",
            "uffd",
            "keyctl",
            "mount",
            "unshare",
            "pidfd_getfd",
            "acct",
        ] {
            let expected = format!("{field}={eperm}");
            assert!(
                report.contains(&expected),
                "{expected} no bloqueado por seccomp allowlist: {report}"
            );
        }
        assert!(
            report.contains("devnull=1"),
            "/dev/null bloqueado: {report}"
        );
        assert!(report.contains("netns=1"), "netns falló: {report}");
        assert!(
            report.contains("netns_diff=1"),
            "netns no difiere del padre: {report}"
        );
        assert!(report.contains("landlock=1"), "landlock falló: {report}");
        assert!(
            report.contains(&format!("passwd={}", libc::EACCES)),
            "/etc/passwd no bloqueado por Landlock: {report}"
        );
    }
}
