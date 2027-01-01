use crate::Host;
use wasos_protocol::{NavGeneration, NetworkAction, NetworkPanel, SessionId};

pub(super) struct Menu {
    session: SessionId,
    generation: NavGeneration,
    page: usize,
    snapshot: NetworkPanel,
}

impl Menu {
    pub fn open(host: &Host, session: SessionId) -> Option<Self> {
        Some(Self {
            session,
            generation: host.nav_current(session).ok()??.generation,
            page: 0,
            snapshot: host.network_panel(session)?,
        })
    }

    pub fn valid(&self, host: &Host, session: SessionId) -> bool {
        self.session == session
            && host
                .nav_validate_generation(session, self.generation)
                .is_ok()
            && host.network_panel_available(session)
    }

    fn count(&self) -> usize {
        self.snapshot.origins.len() + usize::from(self.snapshot.other.requests != 0)
    }

    pub fn rows(&self) -> Vec<String> {
        let mut rows = Vec::new();
        for (name, row) in self
            .snapshot
            .origins
            .iter()
            .map(|(k, r)| (k.as_str(), r))
            .chain(
                std::iter::once(("Otros", &self.snapshot.other)).filter(|(_, r)| r.requests != 0),
            )
            .skip(self.page * 3)
            .take(3)
        {
            let label = if name == "Otros" {
                ""
            } else if row.blocked {
                "Permitir"
            } else {
                "Bloquear"
            };
            rows.push(format!(
                "{label}  {name}\n{} pet.  ↑ {} B   ↓ {} B   {}",
                row.requests,
                row.sent,
                row.received,
                row.reason.unwrap_or("")
            ));
        }
        if rows.is_empty() {
            rows.push("Sin actividad registrada".into())
        }
        rows.resize(3, String::new());
        rows.push(format!(
            "Actualizar / siguiente   {} de {}   ·   {} B",
            self.page + 1,
            self.count().div_ceil(3).max(1),
            self.snapshot.bytes
        ));
        rows.push(
            if self.snapshot.threshold.is_some() {
                "Desactivar aviso de consumo"
            } else {
                "Avisarme al alcanzar 1 GiB"
            }
            .into(),
        );
        rows.push("Borrar estadísticas y conservar bloqueos".into());
        rows
    }

    pub fn select(&mut self, host: &Host, index: usize) {
        let action = match index {
            0..=2 => {
                let Some((name, row)) = self.snapshot.origins.iter().nth(self.page * 3 + index)
                else {
                    return;
                };
                Some(NetworkAction::Block(name.clone(), !row.blocked))
            }
            3 => {
                self.page = (self.page + 1) % self.count().div_ceil(3).max(1);
                None
            }
            4 => Some(NetworkAction::Threshold(
                self.snapshot.threshold.is_none().then_some(1 << 30),
            )),
            5 => {
                self.page = 0;
                Some(NetworkAction::Clear)
            }
            _ => return,
        };
        if let Some(action) = action {
            host.network_action(self.session, action);
        }
        self.snapshot = host.network_panel(self.session).unwrap_or_default();
    }
}
