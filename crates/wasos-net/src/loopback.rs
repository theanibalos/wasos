//! Motor de servicios locales efímeros en `127.0.0.1:<puerto >= 1024>` (SRV01).
//!
//! Solo el proceso host ejecuta `TcpListener::bind` y reenvía chunks acotados por IPC
//! al subproceso Wasm aislado. Ningún socket real cruza hacia el hijo.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, SocketAddrV4, TcpListener, TcpStream};
use wasos_protocol::{
    LOCAL_PORT_MIN, LocalBindAddr, LocalConnId, LocalListenerId, LocalServerAcceptPoll,
    LocalServerError, LocalServerLimits, LocalServerRecvPoll, LocalServerStats, NavGeneration,
    SessionId, VerifiedOrigin,
};

struct ListenerEntry {
    owner: SessionId,
    origin: VerifiedOrigin,
    generation: NavGeneration,
    port: u16,
    listener: TcpListener,
}

struct ConnEntry {
    owner: SessionId,
    listener_id: LocalListenerId,
    origin: VerifiedOrigin,
    generation: NavGeneration,
    stream: TcpStream,
}

pub struct LoopbackServer {
    limits: LocalServerLimits,
    next_listener_id: u64,
    next_conn_id: u64,
    consents: BTreeMap<u64, BTreeSet<u16>>,
    listeners: BTreeMap<u64, ListenerEntry>,
    conns: BTreeMap<u64, ConnEntry>,
    total_bytes_rx: u64,
    total_bytes_tx: u64,
}

impl Default for LoopbackServer {
    fn default() -> Self {
        Self::new()
    }
}

impl LoopbackServer {
    pub fn new() -> Self {
        Self {
            limits: LocalServerLimits::default(),
            next_listener_id: 1,
            next_conn_id: 1,
            consents: BTreeMap::new(),
            listeners: BTreeMap::new(),
            conns: BTreeMap::new(),
            total_bytes_rx: 0,
            total_bytes_tx: 0,
        }
    }

    pub fn set_limits(&mut self, limits: LocalServerLimits) -> Result<(), LocalServerError> {
        let validated = LocalServerLimits::new(
            limits.max_listeners_per_session,
            limits.max_listeners_total,
            limits.max_conns_per_listener,
            limits.max_conns_total,
            limits.max_chunk_bytes,
        )?;
        self.limits = validated;
        Ok(())
    }

    pub fn stats(&self) -> LocalServerStats {
        LocalServerStats {
            active_listeners: self.listeners.len(),
            active_conns: self.conns.len(),
            total_bytes_rx: self.total_bytes_rx,
            total_bytes_tx: self.total_bytes_tx,
        }
    }

    pub fn active_ports(&self, session: SessionId) -> Vec<u16> {
        self.listeners
            .values()
            .filter(|entry| entry.owner == session)
            .map(|entry| entry.port)
            .collect()
    }

    pub fn allow_port(&mut self, session: SessionId, port: u16) -> Result<(), LocalServerError> {
        if port < LOCAL_PORT_MIN {
            return Err(LocalServerError::ForbiddenPort);
        }
        self.consents.entry(session.0).or_default().insert(port);
        Ok(())
    }

    pub fn revoke_port(&mut self, session: SessionId, port: u16) -> bool {
        let revoked = if let Some(ports) = self.consents.get_mut(&session.0) {
            let removed = ports.remove(&port);
            if ports.is_empty() {
                self.consents.remove(&session.0);
            }
            removed
        } else {
            false
        };
        let to_close: Vec<u64> = self
            .listeners
            .iter()
            .filter(|(_, entry)| entry.owner == session && entry.port == port)
            .map(|(&id, _)| id)
            .collect();
        for id in to_close {
            self.listeners.remove(&id);
            self.conns
                .retain(|_, conn| !(conn.owner == session && conn.listener_id.0 == id));
        }
        revoked
    }

    pub fn has_consent(&self, session: SessionId, port: u16) -> bool {
        self.consents
            .get(&session.0)
            .is_some_and(|ports| ports.contains(&port))
    }

    pub fn listen(
        &mut self,
        session: SessionId,
        origin: VerifiedOrigin,
        generation: NavGeneration,
        host: &str,
        port: u16,
    ) -> Result<LocalListenerId, LocalServerError> {
        let addr = LocalBindAddr::parse(host, port)?;
        if !self.has_consent(session, addr.port()) {
            return Err(LocalServerError::ConsentRequired);
        }
        let session_listeners = self
            .listeners
            .values()
            .filter(|entry| entry.owner == session)
            .count();
        if session_listeners >= self.limits.max_listeners_per_session
            || self.listeners.len() >= self.limits.max_listeners_total
        {
            return Err(LocalServerError::QuotaExceeded);
        }
        let listener = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, addr.port()))
            .map_err(|_| LocalServerError::BindFailed)?;
        listener
            .set_nonblocking(true)
            .map_err(|_| LocalServerError::IoFailed)?;
        let id = LocalListenerId(self.next_listener_id);
        self.next_listener_id = self.next_listener_id.wrapping_add(1).max(1);
        self.listeners.insert(
            id.0,
            ListenerEntry {
                owner: session,
                origin,
                generation,
                port: addr.port(),
                listener,
            },
        );
        Ok(id)
    }

    pub fn accept(
        &mut self,
        caller: SessionId,
        origin: &VerifiedOrigin,
        generation: NavGeneration,
        listener_id: LocalListenerId,
    ) -> Result<LocalServerAcceptPoll, LocalServerError> {
        let listener_conns = self
            .conns
            .values()
            .filter(|c| c.listener_id == listener_id)
            .count();
        let total_conns = self.conns.len();
        let entry = self
            .listeners
            .get(&listener_id.0)
            .ok_or(LocalServerError::NotFound)?;
        if entry.owner != caller {
            return Err(LocalServerError::WrongOwner);
        }
        if &entry.origin != origin || entry.generation != generation {
            return Err(LocalServerError::StaleGeneration);
        }
        if listener_conns >= self.limits.max_conns_per_listener
            || total_conns >= self.limits.max_conns_total
        {
            return Err(LocalServerError::QuotaExceeded);
        }
        match entry.listener.accept() {
            Ok((stream, _)) => {
                stream
                    .set_nonblocking(true)
                    .map_err(|_| LocalServerError::IoFailed)?;
                let _ = stream.set_nodelay(true);
                let conn_id = LocalConnId(self.next_conn_id);
                self.next_conn_id = self.next_conn_id.wrapping_add(1).max(1);
                let conn_origin = entry.origin.clone();
                self.conns.insert(
                    conn_id.0,
                    ConnEntry {
                        owner: caller,
                        listener_id,
                        origin: conn_origin,
                        generation,
                        stream,
                    },
                );
                Ok(LocalServerAcceptPoll::Accepted(conn_id))
            }
            Err(err) if err.kind() == ErrorKind::WouldBlock => Ok(LocalServerAcceptPoll::None),
            Err(_) => Err(LocalServerError::IoFailed),
        }
    }

    pub fn recv(
        &mut self,
        caller: SessionId,
        origin: &VerifiedOrigin,
        generation: NavGeneration,
        conn_id: LocalConnId,
        max_len: usize,
    ) -> Result<LocalServerRecvPoll, LocalServerError> {
        let entry = self
            .conns
            .get_mut(&conn_id.0)
            .ok_or(LocalServerError::NotFound)?;
        if entry.owner != caller {
            return Err(LocalServerError::WrongOwner);
        }
        if &entry.origin != origin || entry.generation != generation {
            return Err(LocalServerError::StaleGeneration);
        }
        let cap = max_len.min(self.limits.max_chunk_bytes);
        if cap == 0 {
            return Ok(LocalServerRecvPoll::Empty);
        }
        let mut buf = vec![0u8; cap];
        match entry.stream.read(&mut buf) {
            Ok(0) => {
                self.conns.remove(&conn_id.0);
                Ok(LocalServerRecvPoll::Closed)
            }
            Ok(n) => {
                buf.truncate(n);
                self.total_bytes_rx = self.total_bytes_rx.saturating_add(n as u64);
                Ok(LocalServerRecvPoll::Data(buf))
            }
            Err(err) if err.kind() == ErrorKind::WouldBlock => Ok(LocalServerRecvPoll::Empty),
            Err(_) => {
                self.conns.remove(&conn_id.0);
                Ok(LocalServerRecvPoll::Closed)
            }
        }
    }

    pub fn send(
        &mut self,
        caller: SessionId,
        origin: &VerifiedOrigin,
        generation: NavGeneration,
        conn_id: LocalConnId,
        data: &[u8],
    ) -> Result<usize, LocalServerError> {
        let entry = self
            .conns
            .get_mut(&conn_id.0)
            .ok_or(LocalServerError::NotFound)?;
        if entry.owner != caller {
            return Err(LocalServerError::WrongOwner);
        }
        if &entry.origin != origin || entry.generation != generation {
            return Err(LocalServerError::StaleGeneration);
        }
        if data.len() > self.limits.max_chunk_bytes {
            return Err(LocalServerError::ChunkTooLarge);
        }
        if data.is_empty() {
            return Ok(0);
        }
        match entry.stream.write(data) {
            Ok(n) => {
                self.total_bytes_tx = self.total_bytes_tx.saturating_add(n as u64);
                Ok(n)
            }
            Err(err) if err.kind() == ErrorKind::WouldBlock => Ok(0),
            Err(_) => {
                self.conns.remove(&conn_id.0);
                Err(LocalServerError::Closed)
            }
        }
    }

    pub fn close_conn(
        &mut self,
        caller: SessionId,
        conn_id: LocalConnId,
    ) -> Result<bool, LocalServerError> {
        let Some(entry) = self.conns.get(&conn_id.0) else {
            return Ok(false);
        };
        if entry.owner != caller {
            return Err(LocalServerError::WrongOwner);
        }
        self.conns.remove(&conn_id.0);
        Ok(true)
    }

    pub fn close_listener(
        &mut self,
        caller: SessionId,
        listener_id: LocalListenerId,
    ) -> Result<bool, LocalServerError> {
        let Some(entry) = self.listeners.get(&listener_id.0) else {
            return Ok(false);
        };
        if entry.owner != caller {
            return Err(LocalServerError::WrongOwner);
        }
        self.listeners.remove(&listener_id.0);
        self.conns
            .retain(|_, conn| !(conn.owner == caller && conn.listener_id == listener_id));
        Ok(true)
    }

    pub fn invalidate_generation(&mut self, session: SessionId, new_generation: NavGeneration) {
        self.consents.remove(&session.0);
        self.listeners
            .retain(|_, entry| !(entry.owner == session && entry.generation != new_generation));
        self.conns
            .retain(|_, conn| !(conn.owner == session && conn.generation != new_generation));
    }

    pub fn close_session(&mut self, session: SessionId) {
        self.consents.remove(&session.0);
        self.listeners.retain(|_, entry| entry.owner != session);
        self.conns.retain(|_, conn| conn.owner != session);
    }

    pub fn clear_all(&mut self) {
        self.consents.clear();
        self.listeners.clear();
        self.conns.clear();
    }
}
