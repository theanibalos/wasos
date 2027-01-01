//! Interruptible TCP connect for the dynamic fetch/WebSocket transports.
use std::io;
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use wasos_protocol::TransportCancel;

fn cancelled_error() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, "transport cancelled")
}

pub(crate) fn connect(
    addr: SocketAddr,
    timeout: Duration,
    cancelled: &AtomicBool,
    interrupt: Option<&TransportCancel>,
) -> io::Result<TcpStream> {
    if cancelled.load(Ordering::Acquire) {
        return Err(cancelled_error());
    }
    #[cfg(target_os = "linux")]
    if let Some(interrupt) = interrupt {
        return linux::connect(addr, timeout, interrupt);
    }
    // Legacy direct transport calls and non-Linux loopback: register shutdown
    // before any protocol I/O. Linux uses nonblocking connect below, so even
    // a TCP handshake in progress can be interrupted on revocation.
    let tcp = TcpStream::connect_timeout(&addr, timeout)?;
    if let Some(interrupt) = interrupt {
        let socket = tcp.try_clone()?;
        interrupt
            .start_interruptible(
                move || {
                    let _ = socket.shutdown(Shutdown::Both);
                },
                || (),
            )
            .ok_or_else(cancelled_error)?;
    }
    if cancelled.load(Ordering::Acquire) {
        return Err(cancelled_error());
    }
    Ok(tcp)
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::time::Instant;

    pub(super) fn connect(
        addr: SocketAddr,
        timeout: Duration,
        interrupt: &TransportCancel,
    ) -> io::Result<TcpStream> {
        let family = if addr.is_ipv4() {
            libc::AF_INET
        } else {
            libc::AF_INET6
        };
        // SAFETY: socket returns a new descriptor, transferred exactly once to OwnedFd.
        let raw = unsafe {
            libc::socket(
                family,
                libc::SOCK_STREAM | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
                0,
            )
        };
        if raw < 0 {
            return Err(io::Error::last_os_error());
        }
        let tcp = TcpStream::from(unsafe { OwnedFd::from_raw_fd(raw) });
        let socket = tcp.try_clone()?;
        let deadline = Instant::now() + timeout;
        // The shutdown hook is installed and the first nonblocking connect
        // syscall is ordered under the cancellation lock.
        let started = interrupt
            .start_interruptible(
                move || {
                    let _ = socket.shutdown(Shutdown::Both);
                },
                || start_connect(&tcp, addr),
            )
            .ok_or_else(cancelled_error)?;
        match started {
            Ok(()) => {}
            Err(e) if e.raw_os_error() == Some(libc::EINPROGRESS) => {
                let mut fd = libc::pollfd {
                    fd: tcp.as_raw_fd(),
                    events: libc::POLLOUT,
                    revents: 0,
                };
                loop {
                    if interrupt.is_cancelled() {
                        return Err(cancelled_error());
                    }
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        return Err(io::ErrorKind::TimedOut.into());
                    }
                    // SAFETY: a single valid pollfd; bounded timeout, never a busy loop.
                    let ready = unsafe {
                        libc::poll(&mut fd, 1, remaining.as_millis().clamp(1, 20) as i32)
                    };
                    if ready < 0 {
                        let err = io::Error::last_os_error();
                        if err.kind() == io::ErrorKind::Interrupted {
                            continue;
                        }
                        return Err(err);
                    }
                    if ready > 0 {
                        if let Some(err) = tcp.take_error()? {
                            return Err(err);
                        }
                        break;
                    }
                }
            }
            Err(e) => return Err(e),
        }
        if interrupt.is_cancelled() {
            return Err(cancelled_error());
        }
        tcp.peer_addr()?;
        tcp.set_nonblocking(false)?;
        Ok(tcp)
    }

    fn start_connect(tcp: &TcpStream, addr: SocketAddr) -> io::Result<()> {
        // SAFETY: the initialized sockaddr is of the correct family and length,
        // lives throughout connect and is not retained by the kernel afterwards.
        let rc = unsafe {
            match addr {
                SocketAddr::V4(a) => {
                    let native = libc::sockaddr_in {
                        sin_family: libc::AF_INET as libc::sa_family_t,
                        sin_port: a.port().to_be(),
                        sin_addr: libc::in_addr {
                            s_addr: u32::from_ne_bytes(a.ip().octets()),
                        },
                        sin_zero: [0; 8],
                    };
                    libc::connect(
                        tcp.as_raw_fd(),
                        (&native as *const libc::sockaddr_in).cast(),
                        std::mem::size_of_val(&native) as libc::socklen_t,
                    )
                }
                SocketAddr::V6(a) => {
                    let native = libc::sockaddr_in6 {
                        sin6_family: libc::AF_INET6 as libc::sa_family_t,
                        sin6_port: a.port().to_be(),
                        sin6_flowinfo: a.flowinfo().to_be(),
                        sin6_addr: libc::in6_addr {
                            s6_addr: a.ip().octets(),
                        },
                        sin6_scope_id: a.scope_id(),
                    };
                    libc::connect(
                        tcp.as_raw_fd(),
                        (&native as *const libc::sockaddr_in6).cast(),
                        std::mem::size_of_val(&native) as libc::socklen_t,
                    )
                }
            }
        };
        if rc == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
}
