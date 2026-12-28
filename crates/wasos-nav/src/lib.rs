//! Gestor de historial por sesión, enlace profundo y guardia de mismo origen para WasOS.

use std::collections::BTreeMap;
use wasos_protocol::{
    AppRoute, HistoryEntry, NavError, NavGeneration, NavLimits, NavMode, Provider, SessionId,
    VerifiedOrigin,
};

pub const NAV_PROVIDER_ID: u64 = 12;

struct SessionNav {
    entries: Vec<HistoryEntry>,
    index: usize,
}

/// Gestor de navegación acotada por sesión y origen verificado por el host.
pub struct NavManager {
    limits: NavLimits,
    next_gen: u64,
    sessions: BTreeMap<u64, SessionNav>,
}

impl Default for NavManager {
    fn default() -> Self {
        Self::new()
    }
}

impl Provider for NavManager {
    fn id(&self) -> u64 {
        NAV_PROVIDER_ID
    }

    fn stop(&mut self) {
        self.clear_all();
    }
}

impl NavManager {
    pub fn new() -> Self {
        Self {
            limits: NavLimits::default(),
            next_gen: 1,
            sessions: BTreeMap::new(),
        }
    }

    pub fn with_limits(limits: NavLimits) -> Result<Self, NavError> {
        let validated = NavLimits::new(limits.max_history_per_session, limits.max_sessions)?;
        Ok(Self {
            limits: validated,
            next_gen: 1,
            sessions: BTreeMap::new(),
        })
    }

    pub fn limits(&self) -> NavLimits {
        self.limits
    }

    pub fn active_sessions(&self) -> usize {
        self.sessions.len()
    }

    pub fn history_len(&self, session: SessionId) -> usize {
        self.sessions
            .get(&session.0)
            .map_or(0, |nav| nav.entries.len())
    }

    pub fn can_go_back(&self, session: SessionId) -> bool {
        self.sessions
            .get(&session.0)
            .is_some_and(|nav| nav.index > 0)
    }

    pub fn can_go_forward(&self, session: SessionId) -> bool {
        self.sessions
            .get(&session.0)
            .is_some_and(|nav| nav.index + 1 < nav.entries.len())
    }

    pub fn current(&self, session: SessionId) -> Option<&HistoryEntry> {
        let nav = self.sessions.get(&session.0)?;
        nav.entries.get(nav.index)
    }

    pub fn host_navigate(
        &mut self,
        session: SessionId,
        origin: VerifiedOrigin,
        route: AppRoute,
    ) -> Result<HistoryEntry, NavError> {
        if !self.sessions.contains_key(&session.0) {
            if self.sessions.len() >= self.limits.max_sessions {
                return Err(NavError::HistoryLimitReached);
            }
            let generation = self.alloc_gen();
            let entry = HistoryEntry {
                origin,
                route,
                generation,
            };
            self.sessions.insert(
                session.0,
                SessionNav {
                    entries: vec![entry.clone()],
                    index: 0,
                },
            );
            return Ok(entry);
        }

        let next_gen = self.next_gen;
        let nav = self.sessions.get_mut(&session.0).expect("sesión existente");
        if nav.index + 1 >= self.limits.max_history_per_session {
            return Err(NavError::HistoryLimitReached);
        }
        self.next_gen = next_gen + 1;
        let entry = HistoryEntry {
            origin,
            route,
            generation: NavGeneration(next_gen),
        };
        nav.entries.truncate(nav.index + 1);
        nav.entries.push(entry.clone());
        nav.index = nav.entries.len() - 1;
        Ok(entry)
    }

    pub fn app_route(
        &mut self,
        session: SessionId,
        caller_gen: NavGeneration,
        mode: NavMode,
        raw_route: &str,
    ) -> Result<HistoryEntry, NavError> {
        let Some(nav) = self.sessions.get_mut(&session.0) else {
            return Err(NavError::SessionNotFound);
        };
        let active = &nav.entries[nav.index];
        if caller_gen != active.generation {
            return Err(NavError::StaleGeneration);
        }
        let route = AppRoute::parse(raw_route)?;
        let origin = active.origin.clone();
        match mode {
            NavMode::Push => {
                if nav.index + 1 >= self.limits.max_history_per_session {
                    return Err(NavError::HistoryLimitReached);
                }
                nav.entries.truncate(nav.index + 1);
                let entry = HistoryEntry {
                    origin,
                    route,
                    generation: caller_gen,
                };
                nav.entries.push(entry.clone());
                nav.index = nav.entries.len() - 1;
                Ok(entry)
            }
            NavMode::Replace => {
                nav.entries[nav.index].route = route;
                Ok(nav.entries[nav.index].clone())
            }
        }
    }

    pub fn reload(&mut self, session: SessionId) -> Result<HistoryEntry, NavError> {
        let next_gen = self.next_gen;
        let Some(nav) = self.sessions.get_mut(&session.0) else {
            return Err(NavError::SessionNotFound);
        };
        self.next_gen = next_gen + 1;
        nav.entries[nav.index].generation = NavGeneration(next_gen);
        Ok(nav.entries[nav.index].clone())
    }

    pub fn back(&mut self, session: SessionId) -> Result<Option<HistoryEntry>, NavError> {
        let next_gen = self.next_gen;
        let Some(nav) = self.sessions.get_mut(&session.0) else {
            return Err(NavError::SessionNotFound);
        };
        if nav.index == 0 {
            return Ok(None);
        }
        self.next_gen = next_gen + 1;
        nav.index -= 1;
        nav.entries[nav.index].generation = NavGeneration(next_gen);
        Ok(Some(nav.entries[nav.index].clone()))
    }

    pub fn forward(&mut self, session: SessionId) -> Result<Option<HistoryEntry>, NavError> {
        let next_gen = self.next_gen;
        let Some(nav) = self.sessions.get_mut(&session.0) else {
            return Err(NavError::SessionNotFound);
        };
        if nav.index + 1 >= nav.entries.len() {
            return Ok(None);
        }
        self.next_gen = next_gen + 1;
        nav.index += 1;
        nav.entries[nav.index].generation = NavGeneration(next_gen);
        Ok(Some(nav.entries[nav.index].clone()))
    }

    pub fn validate_generation(
        &self,
        session: SessionId,
        generation: NavGeneration,
    ) -> Result<(), NavError> {
        match self.current(session) {
            Some(entry) if entry.generation == generation => Ok(()),
            _ => Err(NavError::StaleGeneration),
        }
    }

    pub fn close_session(&mut self, session: SessionId) {
        self.sessions.remove(&session.0);
    }

    pub fn clear_all(&mut self) {
        self.sessions.clear();
    }

    fn alloc_gen(&mut self) -> NavGeneration {
        let id = self.next_gen;
        self.next_gen += 1;
        NavGeneration(id)
    }
}
