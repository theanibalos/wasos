pub const CPU_LIMIT_SECS: u64 = 2;
pub const ABI_CPU_LIMIT_SECS: u64 = 3600;
pub const AS_LIMIT_BYTES: u64 = 2 * 1024 * 1024 * 1024;

#[derive(Clone, Copy, Debug)]
pub struct SandboxConfig {
    pub cpu_limit_secs: Option<u64>,
    pub allowed_extra_fds: &'static [i32],
    pub setup_mount_isolation: bool,
}

impl SandboxConfig {
    pub const fn with_cpu(cpu_limit_secs: Option<u64>) -> Self {
        Self {
            cpu_limit_secs,
            allowed_extra_fds: &[],
            setup_mount_isolation: false,
        }
    }
}

/// Valida que todas las máscaras de capacidades reportadas en `/proc/<pid>/status` sean cero.
pub fn validate_status_no_capabilities(status_text: &str) -> std::io::Result<()> {
    for key in ["CapInh:", "CapPrm:", "CapEff:", "CapAmb:"] {
        let Some(val) = status_text
            .lines()
            .find_map(|line| line.strip_prefix(key).map(str::trim))
        else {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("falta campo {key}"),
            ));
        };
        let parsed = u64::from_str_radix(val, 16).map_err(|_| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("valor hexadecimal inválido para {key}: {val}"),
            )
        })?;
        if parsed != 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                format!("capacidad residual en {key} = {val}"),
            ));
        }
    }
    Ok(())
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod linux {
    use super::{AS_LIMIT_BYTES, CPU_LIMIT_SECS, SandboxConfig};
    use std::{
        ffi::{CString, OsString},
        fs::{self, File},
        io::{self, Read, Write},
        os::unix::{
            ffi::OsStrExt,
            io::{AsRawFd, FromRawFd, OwnedFd},
        },
        path::Path,
        ptr,
    };

    const FSIZE_LIMIT_BYTES: u64 = 0;
    const CORE_LIMIT_BYTES: u64 = 0;
    const NOFILE_LIMIT: u64 = 16;
    const AUDIT_ARCH_X86_64: u32 = 0xC000_003E;
    const LINUX_CAPABILITY_VERSION_3: u32 = 0x2008_0522;
    const REQUIRED_MEMFD_SEALS: libc::c_int =
        libc::F_SEAL_SHRINK | libc::F_SEAL_GROW | libc::F_SEAL_SEAL;

    #[repr(C)]
    struct CapUserHeader {
        version: u32,
        pid: libc::c_int,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct CapUserData {
        effective: u32,
        permitted: u32,
        inheritable: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct CloneArgs {
        flags: u64,
        pidfd: u64,
        child_tid: u64,
        parent_tid: u64,
        exit_signal: u64,
        stack: u64,
        stack_size: u64,
        tls: u64,
        set_tid: u64,
        set_tid_size: u64,
        cgroup: u64,
    }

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

    fn verify_allowed_fds(allowed_extra_fds: &[i32]) -> io::Result<()> {
        for &fd in allowed_extra_fds {
            // SAFETY: comprobación fcntl de solo lectura sobre descriptor declarado.
            let seals = unsafe { libc::fcntl(fd, libc::F_GET_SEALS) };
            if seals < 0 || (seals & REQUIRED_MEMFD_SEALS) != REQUIRED_MEMFD_SEALS {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "descriptor extra no es un memfd sellado",
                ));
            }
        }

        // SAFETY: literal C válido terminado en NUL.
        let dir = unsafe { libc::opendir(c"/proc/self/fd".as_ptr()) };
        if dir.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `dir` es válido hasta `closedir`.
        let dir_fd = unsafe { libc::dirfd(dir) };
        let mut rejected = None;
        loop {
            // SAFETY: iteración estándar sobre `DIR*` propio.
            let entry = unsafe { libc::readdir(dir) };
            if entry.is_null() {
                break;
            }
            // SAFETY: `d_name` está terminado en NUL.
            let name = unsafe { std::ffi::CStr::from_ptr((*entry).d_name.as_ptr()) };
            let Ok(text) = name.to_str() else {
                continue;
            };
            if text == "." || text == ".." {
                continue;
            }
            let Ok(fd) = text.parse::<i32>() else {
                rejected = Some(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "entrada inválida en /proc/self/fd",
                ));
                break;
            };
            if fd <= 2 || fd == dir_fd || allowed_extra_fds.contains(&fd) {
                continue;
            }
            rejected = Some(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "descriptor heredado no permitido",
            ));
            break;
        }
        // SAFETY: se cierra exactamente una vez.
        unsafe {
            libc::closedir(dir);
        }
        match rejected {
            Some(err) => Err(err),
            None => Ok(()),
        }
    }

    fn drop_and_verify_capabilities() -> io::Result<()> {
        // SAFETY: limpia capacidades ambiente del hilo actual.
        let amb_rc = unsafe {
            libc::prctl(
                libc::PR_CAP_AMBIENT,
                libc::PR_CAP_AMBIENT_CLEAR_ALL,
                0,
                0,
                0,
            )
        };
        if amb_rc != 0 {
            let err = io::Error::last_os_error();
            if err.raw_os_error() != Some(libc::EINVAL) {
                return Err(err);
            }
        }

        let hdr = CapUserHeader {
            version: LINUX_CAPABILITY_VERSION_3,
            pid: 0,
        };
        let zero = [CapUserData::default(); 2];
        // SAFETY: `hdr` y `zero` son estructuras v3 válidas para el proceso actual.
        let set_rc = unsafe { libc::syscall(libc::SYS_capset, &hdr, zero.as_ptr()) };
        if set_rc != 0 {
            return Err(io::Error::last_os_error());
        }

        let mut check_data = [CapUserData::default(); 2];
        // SAFETY: lectura de verificación sobre estructuras v3 válidas.
        let get_rc = unsafe { libc::syscall(libc::SYS_capget, &hdr, check_data.as_mut_ptr()) };
        if get_rc != 0 {
            return Err(io::Error::last_os_error());
        }
        if check_data
            .iter()
            .any(|d| d.effective != 0 || d.permitted != 0 || d.inheritable != 0)
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "quedaron capacidades residuales tras capset",
            ));
        }
        Ok(())
    }

    fn setup_minimal_mount_ns() -> io::Result<()> {
        // SAFETY: llamadas mount/pivot_root/umount2/rmdir con literales C válidos en mount ns privado.
        unsafe {
            check(libc::mount(
                ptr::null(),
                c"/".as_ptr(),
                ptr::null(),
                libc::MS_REC | libc::MS_PRIVATE,
                ptr::null(),
            ))?;
            check(libc::mount(
                c"tmpfs".as_ptr(),
                c"/tmp".as_ptr(),
                c"tmpfs".as_ptr(),
                libc::MS_NOSUID | libc::MS_NODEV | libc::MS_NOEXEC,
                c"size=64k,mode=0700".as_ptr().cast(),
            ))?;
            let rc = libc::mkdir(c"/tmp/.old".as_ptr(), 0o700);
            if rc != 0 && io::Error::last_os_error().raw_os_error() != Some(libc::EEXIST) {
                return Err(io::Error::last_os_error());
            }
            if libc::syscall(
                libc::SYS_pivot_root,
                c"/tmp".as_ptr(),
                c"/tmp/.old".as_ptr(),
            ) != 0
            {
                return Err(io::Error::last_os_error());
            }
            check(libc::chdir(c"/".as_ptr()))?;
            check(libc::umount2(c"/.old".as_ptr(), libc::MNT_DETACH))?;
            let _ = libc::rmdir(c"/.old".as_ptr());
            check(libc::mount(
                ptr::null(),
                c"/".as_ptr(),
                ptr::null(),
                libc::MS_REMOUNT
                    | libc::MS_RDONLY
                    | libc::MS_NOSUID
                    | libc::MS_NODEV
                    | libc::MS_NOEXEC,
                ptr::null(),
            ))?;
        }
        Ok(())
    }

    pub fn install_allow_all_seccomp_for_test() -> io::Result<()> {
        // SAFETY: PR_SET_NO_NEW_PRIVS es requisito para instalar un filtro seccomp sin privilegios.
        check(unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) })?;
        let mut filter = [bpf_stmt(
            libc::BPF_RET | libc::BPF_K,
            libc::SECCOMP_RET_ALLOW,
        )];
        let prog = libc::sock_fprog {
            len: filter.len() as u16,
            filter: filter.as_mut_ptr(),
        };
        let ret =
            unsafe { libc::syscall(libc::SYS_seccomp, libc::SECCOMP_SET_MODE_FILTER, 0, &prog) };
        if ret == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    pub fn apply_sandbox_with_config_and_hook<F, T>(
        cfg: SandboxConfig,
        before_seccomp: F,
    ) -> io::Result<T>
    where
        F: FnOnce() -> io::Result<T>,
    {
        // 1. Recolección garantizada si muere el padre.
        // SAFETY: prctl sin punteros.
        check(unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) })?;
        // 2. Verificar que no existen descriptores heredados fuera de la lista blanca.
        verify_allowed_fds(cfg.allowed_extra_fds)?;
        // 3. Montaje mínimo de solo lectura cuando estamos aislados en namespaces (PID 1).
        // SAFETY: getpid no tiene efectos secundarios.
        if cfg.setup_mount_isolation && unsafe { libc::getpid() } == 1 {
            setup_minimal_mount_ns()?;
        }
        // 4. Descartar y verificar capacidades en cero.
        drop_and_verify_capabilities()?;
        // 5. Aplicar límites de recursos.
        if let Some(secs) = cfg.cpu_limit_secs {
            set_limit(libc::RLIMIT_CPU, secs)?;
        }
        set_limit(libc::RLIMIT_AS, AS_LIMIT_BYTES)?;
        set_limit(libc::RLIMIT_FSIZE, FSIZE_LIMIT_BYTES)?;
        set_limit(libc::RLIMIT_CORE, CORE_LIMIT_BYTES)?;
        set_limit(libc::RLIMIT_NOFILE, NOFILE_LIMIT)?;
        // 6. Impedir ptrace/core dump y nuevos privilegios.
        check(unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) })?;
        check(unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) })?;
        // Gancho previo a seccomp (p. ej. crear hilo ticker y pool de hilos guest antes de TSYNC).
        let value = before_seccomp()?;
        // Impedir creación de nuevos hilos/procesos tras pre-crear el pool acotado.
        set_limit(libc::RLIMIT_NPROC, 0)?;
        // 7. Instalar filtro seccomp-bpf estricto (TSYNC).
        install_seccomp()?;
        Ok(value)
    }

    pub fn apply_sandbox_with_config(cfg: SandboxConfig) -> io::Result<()> {
        apply_sandbox_with_config_and_hook(cfg, || Ok(()))
    }

    pub fn apply_sandbox_with_cpu(cpu_limit_secs: Option<u64>) -> io::Result<()> {
        apply_sandbox_with_config(SandboxConfig::with_cpu(cpu_limit_secs))
    }

    pub fn apply_sandbox() -> io::Result<()> {
        apply_sandbox_with_cpu(Some(CPU_LIMIT_SECS))
    }

    fn pipe_cloexec() -> io::Result<(OwnedFd, OwnedFd)> {
        let mut fds = [0 as libc::c_int; 2];
        // SAFETY: array válido de 2 enteros.
        check(unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) })?;
        // SAFETY: descriptores recién creados y de propiedad exclusiva.
        Ok(unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) })
    }

    fn write_proc_map(pid: u32, name: &str, content: &str) -> io::Result<()> {
        fs::write(format!("/proc/{pid}/{name}"), content.as_bytes())
    }

    pub struct NamespacedChild {
        pid: libc::pid_t,
        reaped: bool,
        pub stdin: Option<File>,
        pub stdout: Option<File>,
    }

    impl NamespacedChild {
        pub fn id(&self) -> u32 {
            self.pid as u32
        }

        pub fn try_wait(&mut self) -> io::Result<Option<i32>> {
            if self.reaped {
                return Ok(Some(0));
            }
            let mut status: libc::c_int = 0;
            // SAFETY: `status` válido en la pila.
            let rc = unsafe { libc::waitpid(self.pid, &mut status, libc::WNOHANG) };
            if rc < 0 {
                return Err(io::Error::last_os_error());
            }
            if rc == 0 {
                Ok(None)
            } else {
                self.reaped = true;
                Ok(Some(status))
            }
        }

        pub fn kill_and_wait(&mut self) {
            drop(self.stdin.take());
            drop(self.stdout.take());
            if self.reaped {
                return;
            }
            // SAFETY: `self.pid` es hijo directo aún no recogido.
            unsafe {
                let _ = libc::kill(self.pid, libc::SIGKILL);
                let mut status: libc::c_int = 0;
                while libc::waitpid(self.pid, &mut status, 0) < 0 {
                    if io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
                        break;
                    }
                }
            }
            self.reaped = true;
        }
    }

    impl Drop for NamespacedChild {
        fn drop(&mut self) {
            self.kill_and_wait();
        }
    }

    /// Arranca un proceso hijo aislado en namespaces `user`, `net`, `mnt` y `pid` sin degradación.
    pub fn spawn_isolated_process(
        program: &Path,
        args: &[OsString],
        extra_fds: &[(i32, i32)],
        force_deny: bool,
    ) -> io::Result<NamespacedChild> {
        if force_deny {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "namespaces denegados por política",
            ));
        }

        let prog_c = CString::new(program.as_os_str().as_bytes())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "ruta con NUL"))?;
        let mut arg_c = Vec::with_capacity(args.len() + 1);
        arg_c.push(prog_c.clone());
        for a in args {
            arg_c.push(
                CString::new(a.as_bytes())
                    .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "arg con NUL"))?,
            );
        }
        let mut argv_ptrs: Vec<*const libc::c_char> = arg_c.iter().map(|s| s.as_ptr()).collect();
        argv_ptrs.push(ptr::null());
        let envp_ptrs: [*const libc::c_char; 1] = [ptr::null()];

        let (stdin_r, stdin_w) = pipe_cloexec()?;
        let (stdout_r, stdout_w) = pipe_cloexec()?;
        let (sync_r, sync_w) = pipe_cloexec()?;
        let (err_r, err_w) = pipe_cloexec()?;
        let devnull_raw =
            unsafe { libc::open(c"/dev/null".as_ptr(), libc::O_WRONLY | libc::O_CLOEXEC) };
        if devnull_raw < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: descriptor recién abierto.
        let devnull = unsafe { OwnedFd::from_raw_fd(devnull_raw) };

        let clone_args = CloneArgs {
            flags: (libc::CLONE_NEWUSER
                | libc::CLONE_NEWNET
                | libc::CLONE_NEWNS
                | libc::CLONE_NEWPID) as u64,
            exit_signal: libc::SIGCHLD as u64,
            ..CloneArgs::default()
        };

        let max_dst_fd = extra_fds
            .iter()
            .map(|&(_, dst)| dst)
            .max()
            .unwrap_or(2)
            .max(2);

        // SAFETY: `clone3` crea un proceso hijo separado; la rama hija solo ejecuta syscalls
        // async-signal-safe sin reservar memoria ni bloquear mutexes.
        let pid = unsafe {
            libc::syscall(
                libc::SYS_clone3,
                &clone_args,
                std::mem::size_of::<CloneArgs>(),
            ) as libc::pid_t
        };
        if pid < 0 {
            return Err(io::Error::last_os_error());
        }

        if pid == 0 {
            // --- Rama hija (solo syscalls async-signal-safe) ---
            let report_fail_and_exit = |err_fd: libc::c_int, code: i32| -> ! {
                let bytes = code.to_le_bytes();
                unsafe {
                    let _ = libc::write(err_fd, bytes.as_ptr().cast(), bytes.len());
                    libc::_exit(127);
                }
            };
            let err_fd = err_w.as_raw_fd();
            unsafe {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) != 0 {
                    report_fail_and_exit(err_fd, *libc::__errno_location());
                }
                let _ = libc::close(stdin_w.as_raw_fd());
                let _ = libc::close(stdout_r.as_raw_fd());
                let _ = libc::close(sync_w.as_raw_fd());
                let _ = libc::close(err_r.as_raw_fd());

                let mut byte = 0u8;
                loop {
                    let n = libc::read(sync_r.as_raw_fd(), (&mut byte as *mut u8).cast(), 1);
                    if n == 1 {
                        break;
                    }
                    if n == 0 {
                        libc::_exit(126);
                    }
                    if *libc::__errno_location() != libc::EINTR {
                        report_fail_and_exit(err_fd, *libc::__errno_location());
                    }
                }
                let _ = libc::close(sync_r.as_raw_fd());

                if libc::dup2(stdin_r.as_raw_fd(), 0) < 0
                    || libc::dup2(stdout_w.as_raw_fd(), 1) < 0
                    || libc::dup2(devnull.as_raw_fd(), 2) < 0
                {
                    report_fail_and_exit(err_fd, *libc::__errno_location());
                }

                // Copiar primero todos los extra_fds a >= 16 (CLOEXEC) para evitar colisiones
                // con 0..=max_dst_fd o entre src_fd y dst_fd.
                let mut staged = [0 as libc::c_int; 4];
                let n_extra = extra_fds.len().min(staged.len());
                for i in 0..n_extra {
                    let src = extra_fds[i].0;
                    let tmp = libc::fcntl(src, libc::F_DUPFD_CLOEXEC, 16);
                    if tmp < 0 {
                        report_fail_and_exit(err_fd, *libc::__errno_location());
                    }
                    staged[i] = tmp;
                }
                for i in 0..n_extra {
                    let dst_fd = extra_fds[i].1;
                    if libc::dup2(staged[i], dst_fd) < 0 {
                        report_fail_and_exit(err_fd, *libc::__errno_location());
                    }
                }

                // Cerrar cualquier otro descriptor abierto excepto 0..=max_dst_fd y err_fd.
                let start = (max_dst_fd + 1) as libc::c_uint;
                let _ = libc::syscall(
                    libc::SYS_close_range,
                    start,
                    u32::MAX,
                    libc::CLOSE_RANGE_CLOEXEC,
                );

                libc::execve(prog_c.as_ptr(), argv_ptrs.as_ptr(), envp_ptrs.as_ptr());
                report_fail_and_exit(err_fd, *libc::__errno_location());
            }
        }

        // --- Rama padre ---
        drop(stdin_r);
        drop(stdout_w);
        drop(sync_r);
        drop(err_w);
        drop(devnull);

        let mut child = NamespacedChild {
            pid,
            reaped: false,
            stdin: Some(File::from(stdin_w)),
            stdout: Some(File::from(stdout_r)),
        };

        // SAFETY: getuid/getgid no fallan ni tienen efectos secundarios.
        let uid = unsafe { libc::getuid() };
        let gid = unsafe { libc::getgid() };
        let setup_maps = write_proc_map(pid as u32, "setgroups", "deny\n")
            .and_then(|_| write_proc_map(pid as u32, "uid_map", &format!("0 {uid} 1\n")))
            .and_then(|_| write_proc_map(pid as u32, "gid_map", &format!("0 {gid} 1\n")));
        if let Err(err) = setup_maps {
            child.kill_and_wait();
            return Err(err);
        }

        if let Err(err) = File::from(sync_w).write_all(&[1u8]) {
            child.kill_and_wait();
            return Err(err);
        }

        let mut err_buf = [0u8; 4];
        let n = File::from(err_r).read(&mut err_buf).unwrap_or(0);
        if n == 4 {
            let code = i32::from_le_bytes(err_buf);
            child.kill_and_wait();
            return Err(io::Error::from_raw_os_error(code));
        }

        Ok(child)
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub use linux::{
    NamespacedChild, apply_sandbox, apply_sandbox_with_config, apply_sandbox_with_config_and_hook,
    apply_sandbox_with_cpu, install_allow_all_seccomp_for_test, spawn_isolated_process,
};

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
pub fn apply_sandbox_with_config_and_hook<F, T>(
    _cfg: SandboxConfig,
    _before_seccomp: F,
) -> std::io::Result<T>
where
    F: FnOnce() -> std::io::Result<T>,
{
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "sandbox solo disponible en Linux x86_64",
    ))
}

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
pub fn apply_sandbox_with_config(_cfg: SandboxConfig) -> std::io::Result<()> {
    apply_sandbox_with_config_and_hook(_cfg, || Ok(()))
}

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
pub fn apply_sandbox_with_cpu(_cpu_limit_secs: Option<u64>) -> std::io::Result<()> {
    apply_sandbox_with_config(SandboxConfig::with_cpu(_cpu_limit_secs))
}

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
pub fn apply_sandbox() -> std::io::Result<()> {
    apply_sandbox_with_cpu(Some(CPU_LIMIT_SECS))
}

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
pub fn install_allow_all_seccomp_for_test() -> std::io::Result<()> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "seccomp solo disponible en Linux x86_64",
    ))
}
