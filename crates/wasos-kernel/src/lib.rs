//! Núcleo de WasOS.
mod queue;
pub use queue::{Limits, Pending, ReplySlot};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};
use wasos_protocol::{DuplicateProvider, Frame, Provider, Scope, SendError, SessionId, Token};

struct Instance {
    provider: Box<dyn Provider>,
    generation: Arc<()>,
}

/// Identidad del canal nativo, válida para una sola instancia.
pub struct ProviderPort(Weak<()>);

#[derive(Default)]
pub struct Kernel {
    identity: Arc<()>,
    queue: queue::Queue,
    providers: BTreeMap<u64, Instance>,
    last_session: u64,
    slots: Vec<Option<SessionId>>,
}

impl Kernel {
    pub fn provider_count(&self) -> usize {
        self.providers.len()
    }

    pub fn provider_ids(&self) -> impl Iterator<Item = u64> + '_ {
        self.providers.keys().copied()
    }

    pub fn register(&mut self, provider: impl Provider + 'static) -> Result<(), DuplicateProvider> {
        let id = provider.id();
        let std::collections::btree_map::Entry::Vacant(slot) = self.providers.entry(id) else {
            return Err(DuplicateProvider(id));
        };
        slot.insert(Instance {
            provider: Box::new(provider),
            generation: Arc::new(()),
        });
        Ok(())
    }

    pub fn provider_port(&self, id: u64) -> Option<ProviderPort> {
        Some(ProviderPort(Arc::downgrade(
            &self.providers.get(&id)?.generation,
        )))
    }

    pub fn unregister(&mut self, id: u64) -> bool {
        let Some(Instance {
            mut provider,
            generation,
        }) = self.providers.remove(&id)
        else {
            return false;
        };
        drop(generation);
        self.queue.remove_provider(id);
        provider.stop();
        true
    }

    /// Solo el host concede permisos. Evitar que dos puertos asignen el mismo token.
    pub fn grant<C: Fn() -> Instant>(
        &self,
        port: &mut Port<C>,
        scope: Scope,
        ttl: Duration,
    ) -> Option<Token> {
        port.slot?;
        if !Arc::ptr_eq(&self.identity, &port.kernel) {
            return None;
        }
        let channel = self.provider_port(scope.provider)?;
        if ttl.is_zero() {
            return None;
        }
        let expires = (port.clock)().checked_add(ttl)?;
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = NEXT
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .ok()?;
        let token = Token(id);
        port.grants.insert(
            token,
            Grant {
                scope,
                expires,
                channel,
            },
        );
        Some(token)
    }

    /// Generaciones únicas dentro de este núcleo. Al agotarlas, denegar el alta.
    pub fn open_session(&mut self) -> Option<Port> {
        self.open_session_with_clock(Instant::now)
    }

    /// El host proporciona un reloj monotónico.
    pub fn open_session_with_clock<C: Fn() -> Instant>(&mut self, clock: C) -> Option<Port<C>> {
        self.last_session = self.last_session.checked_add(1)?;
        let id = SessionId(self.last_session);
        let slot = self
            .slots
            .iter()
            .position(Option::is_none)
            .unwrap_or_else(|| {
                self.slots.push(None);
                self.slots.len() - 1
            });
        self.slots[slot] = Some(id);
        Some(Port {
            kernel: Arc::clone(&self.identity),
            id,
            slot: Some(slot),
            clock,
            grants: BTreeMap::new(),
        })
    }
}

/// Solo el host conserva el puerto. El guest aporta exclusivamente bytes.
pub struct Port<C = fn() -> Instant> {
    kernel: Arc<()>,
    clock: C,
    slot: Option<usize>,
    id: SessionId,
    grants: BTreeMap<Token, Grant>,
}

struct Grant {
    channel: ProviderPort,
    scope: Scope,
    expires: Instant,
}

impl<C: Fn() -> Instant> Port<C> {
    pub fn id(&self) -> SessionId {
        self.id
    }

    pub fn revoke(&mut self, token: Token) {
        self.grants.remove(&token);
    }

    pub fn authorizes(&self, token: Option<Token>, requested: Scope) -> bool {
        token
            .and_then(|id| self.grants.get(&id))
            .is_some_and(|grant| {
                grant.scope == requested
                    && grant.channel.0.strong_count() != 0
                    && (self.clock)() < grant.expires
            })
    }

    pub fn receive<'a>(&self, bytes: &'a [u8]) -> Result<(SessionId, Frame<'a>), SendError> {
        if self.slot.is_none() {
            return Err(SendError::Denied);
        }
        Ok((
            self.id,
            Frame::decode(bytes).map_err(SendError::InvalidFrame)?,
        ))
    }
}
