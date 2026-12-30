use super::*;

pub(super) fn set_nonblocking(fd: RawFd) -> io::Result<()> {
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 {
        return Err(io::Error::last_os_error());
    }
    let res = unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) };
    if res < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub(super) fn poll_fd(fd: RawFd, events: i16, deadline: Instant) -> Result<(), GpuError> {
    loop {
        let now = Instant::now();
        if now >= deadline {
            return Err(GpuError::TimedOut);
        }
        let rem = deadline - now;
        let timeout_ms = rem.as_millis().min(i32::MAX as u128).max(1) as i32;
        let mut pfd = libc::pollfd {
            fd,
            events,
            revents: 0,
        };
        let rc = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
        if rc > 0 {
            return Ok(());
        }
        if rc == 0 {
            return Err(GpuError::TimedOut);
        }
        let err = io::Error::last_os_error();
        if err.kind() != io::ErrorKind::Interrupted {
            return Err(GpuError::DeviceUnavailable);
        }
    }
}

pub(super) fn write_all_deadline(
    fd: RawFd,
    mut buf: &[u8],
    deadline: Instant,
) -> Result<(), GpuError> {
    while !buf.is_empty() {
        let n = unsafe { libc::write(fd, buf.as_ptr().cast(), buf.len()) };
        if n > 0 {
            buf = &buf[n as usize..];
            continue;
        }
        if n < 0 {
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            if err.kind() == io::ErrorKind::WouldBlock {
                poll_fd(fd, libc::POLLOUT, deadline)?;
                continue;
            }
        }
        return Err(GpuError::DeviceUnavailable);
    }
    Ok(())
}

pub(super) fn read_exact_deadline(
    fd: RawFd,
    mut buf: &mut [u8],
    deadline: Instant,
) -> Result<(), GpuError> {
    while !buf.is_empty() {
        let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
        if n > 0 {
            buf = &mut buf[n as usize..];
            continue;
        }
        if n == 0 {
            return Err(GpuError::DeviceUnavailable);
        }
        let err = io::Error::last_os_error();
        if err.kind() == io::ErrorKind::Interrupted {
            continue;
        }
        if err.kind() == io::ErrorKind::WouldBlock {
            poll_fd(fd, libc::POLLIN, deadline)?;
            continue;
        }
        return Err(GpuError::DeviceUnavailable);
    }
    Ok(())
}

pub(super) fn read_exact_blocking(fd: RawFd, mut buf: &mut [u8]) -> io::Result<bool> {
    let mut read_any = false;
    while !buf.is_empty() {
        let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
        if n > 0 {
            read_any = true;
            buf = &mut buf[n as usize..];
            continue;
        }
        if n == 0 {
            return if !read_any {
                Ok(false)
            } else {
                Err(io::Error::new(io::ErrorKind::UnexpectedEof, "eof"))
            };
        }
        let err = io::Error::last_os_error();
        if err.kind() == io::ErrorKind::Interrupted {
            continue;
        }
        return Err(err);
    }
    Ok(true)
}

pub(super) fn write_reply(fd: RawFd, op: u16, corr: u64, payload: &[u8]) -> io::Result<()> {
    let mut header = [0u8; IPC_HEADER_LEN];
    header[0..2].copy_from_slice(&IPC_VERSION.to_le_bytes());
    header[2..4].copy_from_slice(&op.to_le_bytes());
    header[4..12].copy_from_slice(&corr.to_le_bytes());
    header[12..16].copy_from_slice(&(payload.len() as u32).to_le_bytes());
    write_all_blocking(fd, &header)?;
    if !payload.is_empty() {
        write_all_blocking(fd, payload)?;
    }
    Ok(())
}

pub(super) fn write_all_blocking(fd: RawFd, mut buf: &[u8]) -> io::Result<()> {
    while !buf.is_empty() {
        let n = unsafe { libc::write(fd, buf.as_ptr().cast(), buf.len()) };
        if n > 0 {
            buf = &buf[n as usize..];
            continue;
        }
        let err = io::Error::last_os_error();
        if err.kind() == io::ErrorKind::Interrupted {
            continue;
        }
        return Err(err);
    }
    Ok(())
}

#[cfg(target_os = "linux")]
pub(super) fn send_fd_blocking(sock_fd: RawFd, fd_to_send: RawFd) -> io::Result<()> {
    let marker = [0xFDu8];
    let mut iov = libc::iovec {
        iov_base: marker.as_ptr() as *mut libc::c_void,
        iov_len: marker.len(),
    };
    let cmsg_space = unsafe { libc::CMSG_SPACE(std::mem::size_of::<RawFd>() as u32) as usize };
    let mut cmsg_buf = vec![0u64; cmsg_space.div_ceil(8)];
    let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = cmsg_buf.as_mut_ptr().cast();
    msg.msg_controllen = cmsg_space;

    unsafe {
        let cmsg = libc::CMSG_FIRSTHDR(&msg);
        (*cmsg).cmsg_level = libc::SOL_SOCKET;
        (*cmsg).cmsg_type = libc::SCM_RIGHTS;
        (*cmsg).cmsg_len = libc::CMSG_LEN(std::mem::size_of::<RawFd>() as u32) as usize;
        std::ptr::copy_nonoverlapping(
            &fd_to_send as *const RawFd as *const u8,
            libc::CMSG_DATA(cmsg),
            std::mem::size_of::<RawFd>(),
        );
    }

    loop {
        let n = unsafe { libc::sendmsg(sock_fd, &msg, 0) };
        if n > 0 {
            return Ok(());
        }
        let err = io::Error::last_os_error();
        if err.kind() == io::ErrorKind::Interrupted {
            continue;
        }
        return Err(err);
    }
}

#[cfg(target_os = "linux")]
pub(super) fn recv_fd_deadline(
    sock_fd: RawFd,
    deadline: Instant,
) -> Result<std::os::unix::io::OwnedFd, GpuError> {
    use std::os::unix::io::FromRawFd;
    let mut marker = [0u8; 1];
    let mut iov = libc::iovec {
        iov_base: marker.as_mut_ptr().cast(),
        iov_len: marker.len(),
    };
    let cmsg_space = unsafe { libc::CMSG_SPACE(std::mem::size_of::<RawFd>() as u32) as usize };
    let mut cmsg_buf = vec![0u64; cmsg_space.div_ceil(8)];
    loop {
        let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        msg.msg_control = cmsg_buf.as_mut_ptr().cast();
        msg.msg_controllen = cmsg_space;

        let n = unsafe { libc::recvmsg(sock_fd, &mut msg, libc::MSG_CMSG_CLOEXEC) };
        if n > 0 {
            if marker[0] != 0xFD {
                return Err(GpuError::DeviceUnavailable);
            }
            unsafe {
                let mut cmsg = libc::CMSG_FIRSTHDR(&msg);
                while !cmsg.is_null() {
                    if (*cmsg).cmsg_level == libc::SOL_SOCKET
                        && (*cmsg).cmsg_type == libc::SCM_RIGHTS
                    {
                        let mut raw_fd: RawFd = -1;
                        std::ptr::copy_nonoverlapping(
                            libc::CMSG_DATA(cmsg),
                            &mut raw_fd as *mut RawFd as *mut u8,
                            std::mem::size_of::<RawFd>(),
                        );
                        if raw_fd >= 0 {
                            return Ok(std::os::unix::io::OwnedFd::from_raw_fd(raw_fd));
                        }
                    }
                    cmsg = libc::CMSG_NXTHDR(&msg, cmsg);
                }
            }
            return Err(GpuError::DeviceUnavailable);
        }
        if n == 0 {
            return Err(GpuError::DeviceUnavailable);
        }
        let err = io::Error::last_os_error();
        if err.kind() == io::ErrorKind::WouldBlock {
            poll_fd(sock_fd, libc::POLLIN, deadline)?;
            continue;
        }
        if err.kind() == io::ErrorKind::Interrupted {
            continue;
        }
        return Err(GpuError::DeviceUnavailable);
    }
}
