pub const CPU_LIMIT_SECS: u64 = 2;
pub const ABI_CPU_LIMIT_SECS: u64 = 60;
pub const AS_LIMIT_BYTES: u64 = 2 * 1024 * 1024 * 1024;

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod linux {
    use super::{AS_LIMIT_BYTES, CPU_LIMIT_SECS};
    use std::io;

    const FSIZE_LIMIT_BYTES: u64 = 0;
    const CORE_LIMIT_BYTES: u64 = 0;
    const NOFILE_LIMIT: u64 = 16;
    const AUDIT_ARCH_X86_64: u32 = 0xC000_003E;

    const ALLOWED: &[libc::c_long] = &[
        libc::SYS_read,
        libc::SYS_write,
        libc::SYS_writev,
        libc::SYS_close,
        libc::SYS_fstat,
        libc::SYS_lseek,
        libc::SYS_mmap,
        libc::SYS_mprotect,
        libc::SYS_munmap,
        libc::SYS_brk,
        libc::SYS_mremap,
        libc::SYS_madvise,
        libc::SYS_rt_sigaction,
        libc::SYS_rt_sigprocmask,
        libc::SYS_rt_sigreturn,
        libc::SYS_sigaltstack,
        libc::SYS_futex,
        libc::SYS_clock_gettime,
        libc::SYS_getrandom,
        libc::SYS_getpid,
        libc::SYS_gettid,
        libc::SYS_sched_yield,
        libc::SYS_sched_getaffinity,
        libc::SYS_rseq,
        libc::SYS_restart_syscall,
        libc::SYS_exit,
        libc::SYS_exit_group,
    ];

    const _: () = assert!(ALLOWED.len() <= u8::MAX as usize);

    fn check(ret: libc::c_int) -> io::Result<()> {
        if ret == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    fn set_limit(resource: libc::__rlimit_resource_t, max: u64) -> io::Result<()> {
        let mut current = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: puntero válido a struct rlimit inicializada.
        check(unsafe { libc::getrlimit(resource, &mut current) })?;
        let effective = max.min(current.rlim_max);
        let limit = libc::rlimit {
            rlim_cur: effective,
            rlim_max: effective,
        };
        // SAFETY: puntero válido a struct rlimit y effective <= rlim_max actual.
        check(unsafe { libc::setrlimit(resource, &limit) })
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

    fn install_seccomp() -> io::Result<()> {
        let mut filter = Vec::with_capacity(6 + ALLOWED.len());
        // offset 4 = seccomp_data.arch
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
        // offset 0 = seccomp_data.nr
        filter.push(bpf_stmt(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0));

        let count = ALLOWED.len();
        for (i, &nr) in ALLOWED.iter().enumerate() {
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
        // SAFETY: PR_SET_NO_NEW_PRIVS ya está activo y prog apunta a filter válido durante la llamada.
        let ret = unsafe {
            libc::syscall(
                libc::SYS_seccomp,
                libc::SECCOMP_SET_MODE_FILTER,
                libc::SECCOMP_FILTER_FLAG_TSYNC,
                &prog,
            )
        };
        if ret == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    pub fn apply_sandbox_with_cpu(cpu_limit_secs: Option<u64>) -> io::Result<()> {
        if let Some(secs) = cpu_limit_secs {
            set_limit(libc::RLIMIT_CPU, secs)?;
        }
        set_limit(libc::RLIMIT_AS, AS_LIMIT_BYTES)?;
        set_limit(libc::RLIMIT_FSIZE, FSIZE_LIMIT_BYTES)?;
        set_limit(libc::RLIMIT_CORE, CORE_LIMIT_BYTES)?;
        set_limit(libc::RLIMIT_NOFILE, NOFILE_LIMIT)?;

        // SAFETY: llamadas prctl sin punteros ni efectos fuera del proceso actual.
        check(unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) })?;
        check(unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) })?;
        install_seccomp()
    }

    pub fn apply_sandbox() -> io::Result<()> {
        apply_sandbox_with_cpu(Some(CPU_LIMIT_SECS))
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub use linux::{apply_sandbox, apply_sandbox_with_cpu};

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
pub fn apply_sandbox_with_cpu(_cpu_limit_secs: Option<u64>) -> std::io::Result<()> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "sandbox solo disponible en Linux x86_64",
    ))
}

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
pub fn apply_sandbox() -> std::io::Result<()> {
    apply_sandbox_with_cpu(Some(CPU_LIMIT_SECS))
}
