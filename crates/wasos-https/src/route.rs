//! Linux: consultar la ruta efectiva del destino fijado antes de abrir TCP.
//! Aceptar sólo la ruta por defecto vía gateway en la tabla principal.
use std::net::SocketAddr;

pub(crate) fn public(addr: SocketAddr) -> bool {
    if !wasos_protocol::is_public_ip(addr.ip()) {
        return false;
    }
    #[cfg(target_os = "linux")]
    {
        linux::lookup(addr).is_some()
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::{
        net::{IpAddr, SocketAddr},
        os::fd::{AsRawFd, FromRawFd, OwnedFd},
    };
    // nlmsghdr + rtmsg + atributos alineados a 4 bytes. No reinterpretar memoria no alineada.
    fn word(bytes: &[u8]) -> Option<u32> {
        Some(u32::from_ne_bytes(bytes.get(..4)?.try_into().ok()?))
    }
    fn half(bytes: &[u8]) -> Option<u16> {
        Some(u16::from_ne_bytes(bytes.get(..2)?.try_into().ok()?))
    }
    fn attr(buf: &mut Vec<u8>, kind: u16, data: &[u8]) {
        buf.extend_from_slice(&((data.len() + 4) as u16).to_ne_bytes());
        buf.extend_from_slice(&kind.to_ne_bytes());
        buf.extend_from_slice(data);
        buf.resize(buf.len().next_multiple_of(4), 0);
    }
    pub(super) fn lookup(addr: SocketAddr) -> Option<()> {
        let iface = route_index(addr)?;
        let mut name = [0u8; libc::IF_NAMESIZE];
        // SAFETY: buffer de IF_NAMESIZE, inicializado y acotado.
        if unsafe { libc::if_indextoname(iface, name.as_mut_ptr().cast()) }.is_null() {
            return None;
        }
        let name = std::str::from_utf8(&name[..name.iter().position(|b| *b == 0)?]).ok()?;
        std::path::Path::new("/sys/class/net")
            .join(name)
            .join("device")
            .exists()
            .then_some(())
    }
    fn route_index(addr: SocketAddr) -> Option<u32> {
        let (family, ip) = match addr.ip() {
            IpAddr::V4(a) => (libc::AF_INET as u8, a.octets().to_vec()),
            IpAddr::V6(a) => (libc::AF_INET6 as u8, a.octets().to_vec()),
        };
        let mut req = vec![0u8; 28];
        req[4..6].copy_from_slice(&libc::RTM_GETROUTE.to_ne_bytes());
        req[6..8].copy_from_slice(&1u16.to_ne_bytes());
        req[8] = 1;
        req[16] = family;
        req[17] = (ip.len() * 8) as u8;
        // Sin LOOKUP_TABLE IPv4 puede informar MAIN incluso con reglas de otra tabla.
        let flags = 0x2000u32 | 0x1000; // RTM_F_FIB_MATCH | RTM_F_LOOKUP_TABLE
        req[24..28].copy_from_slice(&flags.to_ne_bytes());
        attr(&mut req, 1, &ip); // RTA_DST
        attr(&mut req, 27, &[6]); // RTA_IP_PROTO TCP
        attr(&mut req, 29, &addr.port().to_be_bytes()); // RTA_DPORT
        let len = req.len() as u32;
        req[..4].copy_from_slice(&len.to_ne_bytes());
        // SAFETY: socket nuevo, propiedad exclusiva transferida una vez a OwnedFd.
        let raw = unsafe {
            libc::socket(
                libc::AF_NETLINK,
                libc::SOCK_RAW | libc::SOCK_CLOEXEC,
                libc::NETLINK_ROUTE,
            )
        };
        if raw < 0 {
            return None;
        }
        let fd = unsafe { OwnedFd::from_raw_fd(raw) };
        // SAFETY: netlink sin connect envía al kernel. Buffers válidos durante las llamadas.
        if unsafe { libc::send(fd.as_raw_fd(), req.as_ptr().cast(), req.len(), 0) }
            != req.len() as isize
        {
            return None;
        }
        let mut buf = [0u8; 4096];
        // SAFETY: recv no escribe más de buf.len(); MSG_TRUNC se comprueba al acotar la respuesta.
        let n = unsafe {
            libc::recv(
                fd.as_raw_fd(),
                buf.as_mut_ptr().cast(),
                buf.len(),
                libc::MSG_DONTWAIT | libc::MSG_TRUNC,
            )
        };
        parse(buf.get(..usize::try_from(n).ok()?)?, family)
    }
    fn parse(buf: &[u8], family: u8) -> Option<u32> {
        let msg = buf.get(..word(buf)? as usize)?;
        if msg.len() < 28
            || half(&msg[4..])? != libc::RTM_NEWROUTE
            || word(&msg[8..])? != 1
            || msg[16] != family
            || msg[17] != 0
            || msg[18] != 0
            || msg[20] != 254
            || msg[22] != 0
            || msg[23] != 1
        {
            return None;
        }
        let mut attrs = &msg[28..];
        let mut gateway = false;
        let mut iface = None;
        while !attrs.is_empty() {
            let n = half(attrs)? as usize;
            let data = attrs.get(4..n)?;
            match half(&attrs[2..])? {
                4 => iface = Some(word(data)?),
                5 => {
                    gateway = data.len() == if family == 2 { 4 } else { 16 }
                        && data.iter().any(|b| *b != 0)
                }
                15 if word(data)? != 254 => return None,
                // Linux expande el salto de anuncios IPv6 en OIF y GATEWAY.
                // Exigir ambos incluso si aparece RTA_NH_ID.
                30 if family != 10 || msg[21] != 9 || data.len() != 4 || word(data)? == 0 => {
                    return None;
                }
                9 | 18 | 21 | 22 => return None,
                _ => {}
            }
            attrs = attrs.get(n.next_multiple_of(4)..)?;
        }
        iface.filter(|i| *i != 0 && gateway)
    }
    #[test]
    fn kernel_routes() {
        let v4 = "93.184.216.34:443".parse().unwrap();
        let v6 = "[2606:4700:4700::1111]:443".parse().unwrap();
        assert_eq!(route_index("127.0.0.1:443".parse().unwrap()), None);
        assert_eq!(route_index("[::1]:443".parse().unwrap()), None);
        match std::env::var("WASOS_ROUTE_CASE").as_deref() {
            Ok("uplink") => {
                assert!(super::public(v4));
                assert!(super::public(v6));
            }
            Ok("default") => {
                assert!(route_index(v4).is_some());
                assert!(route_index(v6).is_some());
                assert!(!super::public(v4));
                assert!(!super::public(v6));
            }
            Ok("internal") => {
                assert_eq!(route_index(v4), None);
                assert_eq!(route_index(v6), None);
            }
            Err(std::env::VarError::NotPresent) => (),
            _ => panic!("WASOS_ROUTE_CASE desconocido"),
        }
    }
    #[test]
    fn default_only() {
        for family in [2, 10] {
            let mut msg = vec![0; 28];
            msg[4..6].copy_from_slice(&libc::RTM_NEWROUTE.to_ne_bytes());
            msg[8] = 1;
            msg[16] = family;
            msg[20] = 254;
            msg[23] = 1;
            attr(&mut msg, 4, &2u32.to_ne_bytes());
            attr(&mut msg, 5, &vec![1; if family == 2 { 4 } else { 16 }]);
            let n = msg.len() as u32;
            msg[..4].copy_from_slice(&n.to_ne_bytes());
            assert_eq!(parse(&msg, family), Some(2));
            msg[17] = 24;
            assert_eq!(parse(&msg, family), None);
            msg[17] = 0;
            msg[20] = 9;
            assert_eq!(parse(&msg, family), None);
            assert_eq!(parse(&msg[..20], family), None);
        }
    }
}
