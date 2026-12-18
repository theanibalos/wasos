use super::{Kernel, Port, ProviderPort};
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Instant;
use wasos_protocol::{Frame, RequestId, Scope, SendError, SessionId, Token};

#[derive(Default)]
pub struct Limits {
    pub per_sender: usize,
    pub per_receiver: usize,
    pub total: usize,
}

#[derive(Default)]
pub(super) struct Queue {
    last_request: u64,
    limits: Limits,
    items: VecDeque<Pending>,
    turns: VecDeque<SessionId>,
}

/// Trabajo pendiente del host. La admisión no autoriza la entrega.
pub struct Pending {
    id: RequestId,
    sender: SessionId,
    scope: Scope,
    token: Token,
    bytes: Box<[u8]>,
}

impl Pending {
    pub fn sender(&self) -> SessionId {
        self.sender
    }

    /// Solo liberar la trama tras comprobar de nuevo el permiso.
    pub fn dispatch<C: Fn() -> Instant>(self, port: &Port<C>) -> Option<(ReplySlot, Box<[u8]>)> {
        if self.sender != port.id() || !port.authorizes(Some(self.token), self.scope) {
            return None;
        }
        let slot = ReplySlot {
            id: Some(self.id),
            sender: self.sender,
            scope: self.scope,
            token: self.token,
        };
        Some((slot, self.bytes))
    }
}

/// El host conserva este estado de un solo uso y obtiene el proveedor del canal.
pub struct ReplySlot {
    id: Option<RequestId>,
    sender: SessionId,
    scope: Scope,
    token: Token,
}

impl ReplySlot {
    pub fn route(&self) -> Option<(RequestId, Scope)> {
        self.id.map(|id| (id, self.scope))
    }

    pub fn complete<C: Fn() -> Instant>(
        &mut self,
        port: &Port<C>,
        provider: &ProviderPort,
        id: RequestId,
        bytes: &[u8],
        commit: impl FnOnce(SessionId, Frame<'_>),
    ) -> bool {
        if self.id != Some(id)
            || !port
                .grants
                .get(&self.token)
                .is_some_and(|g| g.channel.0.ptr_eq(&provider.0))
            || self.sender != port.id()
        {
            return false;
        }
        let Ok(frame) = Frame::decode(bytes) else {
            return false;
        };
        if !port.authorizes(Some(self.token), self.scope) {
            return false;
        }
        self.id = None;
        commit(self.sender, frame);
        true
    }
}

impl Queue {
    pub(super) fn remove_provider(&mut self, id: u64) {
        self.items.retain(|m| m.scope.provider != id);
        self.turns
            .retain(|sender| self.items.iter().any(|m| m.sender == *sender));
    }
}

impl Kernel {
    pub fn with_limits(limits: Limits) -> Self {
        Self {
            queue: Queue {
                items: VecDeque::with_capacity(limits.total),
                turns: VecDeque::with_capacity(limits.total),
                last_request: 0,
                limits,
            },
            ..Self::default()
        }
    }

    /// Invalida el puerto antes de liberar su lugar. El cierre es síncrono.
    pub fn close_session<C>(&mut self, port: &mut Port<C>) {
        if !Arc::ptr_eq(&self.identity, &port.kernel) {
            return;
        }
        let Some(slot) = port.slot.take() else { return };
        port.grants.clear();
        self.queue.items.retain(|m| m.sender != port.id);
        self.queue.turns.retain(|id| *id != port.id);
        self.slots[slot] = None;
    }

    pub fn try_send<C: Fn() -> Instant>(
        &mut self,
        port: &Port<C>,
        token: Token,
        scope: Scope,
        bytes: &[u8],
    ) -> Result<RequestId, SendError> {
        if !Arc::ptr_eq(&self.identity, &port.kernel)
            || port.slot.and_then(|i| self.slots[i]) != Some(port.id)
        {
            return Err(SendError::Denied);
        }
        if !self.providers.contains_key(&scope.provider) {
            return Err(SendError::Unavailable);
        }
        if !port.authorizes(Some(token), scope) {
            return Err(SendError::Denied);
        }
        let (sender, _) = port.receive(bytes)?;
        let Queue {
            items,
            limits,
            turns,
            last_request,
        } = &mut self.queue;
        if items.len() >= limits.total
            || items.iter().filter(|m| m.sender == sender).count() >= limits.per_sender
            || items
                .iter()
                .filter(|m| m.scope.provider == scope.provider)
                .count()
                >= limits.per_receiver
        {
            return Err(SendError::Full);
        }
        *last_request = last_request.checked_add(1).ok_or(SendError::Denied)?;
        let id = RequestId(*last_request);
        if !turns.contains(&sender) {
            turns.push_back(sender);
        }
        items.push_back(Pending {
            id,
            sender,
            scope,
            token,
            bytes: bytes.into(),
        });
        Ok(id)
    }

    pub fn pop_pending(&mut self) -> Option<Pending> {
        let Queue { items, turns, .. } = &mut self.queue;
        let sender = turns.pop_front()?;
        let first = items
            .iter()
            .position(|m| m.sender == sender)
            .expect("cada turno corresponde a un emisor con trabajo pendiente");
        let pending = items.remove(first);
        if items.iter().any(|m| m.sender == sender) {
            turns.push_back(sender);
        }
        pending
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    struct Stub(u64);
    impl wasos_protocol::Provider for Stub {
        fn id(&self) -> u64 {
            self.0
        }
    }
    fn test_kernel(limits: Limits) -> Kernel {
        let mut k = Kernel::with_limits(limits);
        for id in 1..=3 {
            k.register(Stub(id)).unwrap();
        }
        k
    }

    const A: Scope = Scope {
        provider: 1,
        operation: 1,
        resource: 1,
    };
    const B: Scope = Scope { provider: 2, ..A };
    const TTL: Duration = Duration::from_secs(1);
    const FRAME: &[u8] = &[1, 1, 0, 1, 42];

    #[test]
    fn queue_recovers() {
        let now = Instant::now();
        let mut k = test_kernel(Limits {
            per_sender: 1,
            per_receiver: 1,
            total: 1,
        });
        let mut p = k.open_session_with_clock(|| now).unwrap();
        let t = k.grant(&mut p, A, TTL).unwrap();
        assert_eq!(k.try_send(&p, t, B, FRAME), Err(SendError::Denied));
        assert!(matches!(
            k.try_send(&p, t, A, &[]),
            Err(SendError::InvalidFrame(_))
        ));
        for _ in 0..2 {
            k.try_send(&p, t, A, FRAME).unwrap();
            assert_eq!(k.try_send(&p, t, A, FRAME), Err(SendError::Full));
            let m = k.pop_pending().unwrap();
            assert_eq!(
                (m.sender, m.scope, m.token, &*m.bytes),
                (p.id(), A, t, FRAME)
            );
            assert!(k.pop_pending().is_none());
        }
    }

    #[test]
    fn queue_flood() {
        let now = Instant::now();
        let mut k = test_kernel(Limits {
            per_sender: 1,
            per_receiver: 1,
            total: 2,
        });
        let mut p = k.open_session_with_clock(|| now).unwrap();
        let mut q = k.open_session_with_clock(|| now).unwrap();
        let mut foreign_kernel = test_kernel(Limits::default());
        let mut outsider = foreign_kernel.open_session_with_clock(|| now).unwrap();
        let foreign = foreign_kernel.grant(&mut outsider, A, TTL).unwrap();
        assert_eq!(
            k.try_send(&outsider, foreign, A, FRAME),
            Err(SendError::Denied)
        );
        let pa = k.grant(&mut p, A, TTL).unwrap();
        let pb = k.grant(&mut p, B, TTL).unwrap();
        let qa = k.grant(&mut q, A, TTL).unwrap();
        let qb = k.grant(&mut q, B, TTL).unwrap();
        let capacity = k.queue.items.capacity();
        k.try_send(&p, pa, A, FRAME).unwrap();
        for _ in 0..1000 {
            assert_eq!(k.try_send(&p, pb, B, FRAME), Err(SendError::Full));
            assert_eq!(k.try_send(&q, qa, A, FRAME), Err(SendError::Full));
        }
        assert_eq!(k.queue.items.len(), 1);
        k.try_send(&q, qb, B, FRAME).unwrap();
        let mut r = k.open_session_with_clock(|| now).unwrap();
        let c = Scope { provider: 3, ..A };
        let rc = k.grant(&mut r, c, TTL).unwrap();
        for _ in 0..1000 {
            assert_eq!(k.try_send(&r, rc, c, FRAME), Err(SendError::Full));
        }
        assert_eq!(k.queue.items.len(), 2);
        assert_eq!(k.queue.items.capacity(), capacity);
        assert_eq!(k.pop_pending().unwrap().token, pa);
        k.try_send(&r, rc, c, FRAME).unwrap();
    }

    #[test]
    fn fair_delivery() {
        let now = Instant::now();
        let mut k = test_kernel(Limits {
            per_sender: 3,
            per_receiver: 6,
            total: 6,
        });
        let mut ids = Vec::new();
        for count in [3, 1, 2] {
            let mut p = k.open_session_with_clock(|| now).unwrap();
            ids.push(p.id());
            let token = k.grant(&mut p, A, TTL).unwrap();
            for seq in 0..count {
                k.try_send(&p, token, A, &[1, 1, 0, 1, seq]).unwrap();
            }
        }
        for (i, seq) in [(0, 0), (1, 0), (2, 0), (0, 1), (2, 1), (0, 2)] {
            let m = k.pop_pending().unwrap();
            assert_eq!((m.sender, m.bytes[4]), (ids[i], seq));
        }
        assert!(k.pop_pending().is_none());
    }

    #[test]
    fn no_starvation() {
        let now = Instant::now();
        let mut k = test_kernel(Limits {
            per_sender: 4,
            per_receiver: 5,
            total: 5,
        });
        let mut busy = k.open_session_with_clock(|| now).unwrap();
        let mut other = k.open_session_with_clock(|| now).unwrap();
        let flood = k.grant(&mut busy, A, TTL).unwrap();
        let normal = k.grant(&mut other, A, TTL).unwrap();
        for _ in 0..4 {
            k.try_send(&busy, flood, A, FRAME).unwrap();
        }
        for _ in 0..100 {
            assert_eq!(k.try_send(&busy, flood, A, FRAME), Err(SendError::Full));
            k.try_send(&other, normal, A, FRAME).unwrap();
            assert_eq!(k.pop_pending().unwrap().sender, busy.id());
            k.try_send(&busy, flood, A, FRAME).unwrap();
            assert_eq!(k.pop_pending().unwrap().sender, other.id());
        }
        k.try_send(&other, normal, A, FRAME).unwrap();
        assert_eq!(k.queue.items.len(), 5);
        // El host revoca directamente, sin esperar espacio ni consumir turnos.
        busy.revoke(flood);
        assert_eq!(k.try_send(&busy, flood, A, FRAME), Err(SendError::Denied));
        assert_eq!(k.queue.items.len(), 5);
    }

    #[test]
    fn session_cleanup() {
        let now = std::cell::Cell::new(Instant::now());
        let mut k = test_kernel(Limits {
            per_sender: 1,
            per_receiver: 1,
            total: 1,
        });
        for _ in 0..2 {
            let mut p = k.open_session_with_clock(|| now.get()).unwrap();
            let expired = k.grant(&mut p, B, TTL).unwrap();
            now.set(now.get() + TTL);
            assert!(!p.authorizes(Some(expired), B));
            let token = k.grant(&mut p, A, TTL).unwrap();
            k.try_send(&p, token, A, FRAME).unwrap();
            k.close_session(&mut p);
            assert!(p.grants.is_empty());
            assert!(k.queue.items.is_empty());
            assert!(k.queue.turns.is_empty());
            assert_eq!(k.slots, [None]);
        }
    }

    #[test]
    fn close_under_load() {
        let now = Instant::now();
        let mut k = test_kernel(Limits {
            per_sender: 2,
            per_receiver: 3,
            total: 3,
        });
        let mut old = k.open_session_with_clock(|| now).unwrap();
        let mut live = k.open_session_with_clock(|| now).unwrap();
        let slot = old.slot.unwrap();
        let t = k.grant(&mut old, A, TTL).unwrap();
        let good = k.grant(&mut live, A, TTL).unwrap();
        let id = k.try_send(&old, t, A, FRAME).unwrap();
        let (mut reply, _) = k.pop_pending().unwrap().dispatch(&old).unwrap();
        k.try_send(&old, t, A, FRAME).unwrap();
        let pending = k.pop_pending().unwrap();
        for _ in 0..2 {
            k.try_send(&old, t, A, FRAME).unwrap();
        }
        k.try_send(&live, good, A, FRAME).unwrap();
        assert_eq!(k.try_send(&live, good, A, FRAME), Err(SendError::Full));
        Kernel::default().close_session(&mut old);
        assert!(old.authorizes(Some(t), A));
        k.close_session(&mut old);
        k.close_session(&mut old);
        let mut new = k.open_session_with_clock(|| now).unwrap();
        assert_eq!(new.slot, Some(slot));
        assert_ne!(new.id(), old.id());
        let fresh = k.grant(&mut new, A, TTL).unwrap();
        k.close_session(&mut old);
        assert!(k.grant(&mut old, A, TTL).is_none());
        assert_eq!(old.receive(FRAME), Err(SendError::Denied));
        assert_eq!(k.try_send(&old, t, A, FRAME), Err(SendError::Denied));
        assert_eq!(k.try_send(&new, t, A, FRAME), Err(SendError::Denied));
        assert!(pending.dispatch(&old).is_none());
        assert!(!reply.complete(
            &old,
            &k.provider_port(1).unwrap(),
            id,
            FRAME,
            |_, _| panic!()
        ));
        assert!(!reply.complete(
            &new,
            &k.provider_port(1).unwrap(),
            id,
            FRAME,
            |_, _| panic!()
        ));
        for _ in 0..2 {
            k.try_send(&new, fresh, A, FRAME).unwrap();
        }
        assert!(k.pop_pending().unwrap().dispatch(&live).is_some());
        assert!(k.pop_pending().unwrap().dispatch(&new).is_some());
        k.close_session(&mut new);
        k.close_session(&mut live);
        assert!(k.pop_pending().is_none());
    }
}
