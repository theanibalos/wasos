use super::*;
use wasos_protocol::{NetworkAction, NetworkPanel, NetworkRow};

const MAX_TABS: usize = 64;
const MAX_ORIGINS: usize = 64;

#[derive(Default)]
pub(super) struct Activity {
    panel: NetworkPanel,
    // Viven exactamente lo que los handles acotados del ejecutor.
    pub fetch: BTreeMap<u64, String>,
    pub ws: BTreeMap<u64, String>,
    notice: bool,
}

pub(super) fn https(url: &NetUrl) -> String {
    wasos_protocol::network_origin_key("https", url.host(), url.port())
}
pub(super) fn wss(url: &WsUrl) -> String {
    wasos_protocol::network_origin_key("wss", url.host(), url.port())
}

impl Activity {
    fn row<'a>(panel: &'a mut NetworkPanel, name: &str) -> &'a mut NetworkRow {
        let rows = &mut panel.origins;
        if rows.len() >= MAX_ORIGINS && !rows.contains_key(name) {
            return &mut panel.other;
        }
        if !rows.contains_key(name) {
            rows.insert(name.to_owned(), NetworkRow::default());
        }
        rows.get_mut(name).unwrap()
    }
    pub fn begin(&mut self, name: &str) -> bool {
        let row = Self::row(&mut self.panel, name);
        row.requests = row.requests.saturating_add(1);
        if row.blocked {
            self.reject(name, "Bloqueo manual");
            return false;
        }
        true
    }
    pub fn reject(&mut self, name: &str, reason: &'static str) {
        let row = Self::row(&mut self.panel, name);
        row.rejected = row.rejected.saturating_add(1);
        row.reason = Some(reason);
    }
    pub fn account(&mut self, name: &str, tx: usize, rx: usize) {
        Self::add(&mut self.panel, &mut self.notice, name, tx, rx)
    }
    fn add(panel: &mut NetworkPanel, notice: &mut bool, name: &str, tx: usize, rx: usize) {
        let row = if let Some(row) = panel.origins.get_mut(name) {
            row
        } else {
            Self::row(panel, name)
        };
        row.sent = row.sent.saturating_add(tx as u64);
        row.received = row.received.saturating_add(rx as u64);
        let before = panel.bytes;
        panel.bytes = before.saturating_add(tx as u64).saturating_add(rx as u64);
        if panel
            .threshold
            .is_some_and(|n| before < n && n <= panel.bytes)
        {
            *notice = true
        }
    }
    pub fn opened(&mut self, name: String, id: u64) {
        let row = Self::row(&mut self.panel, &name);
        row.channels = row.channels.saturating_add(1);
        self.ws.insert(id, name);
    }
    pub fn ws_bytes(&mut self, id: u64, tx: usize, rx: usize) {
        if let Some(name) = self.ws.get(&id) {
            Self::add(&mut self.panel, &mut self.notice, name, tx, rx);
        }
    }
}

impl NetService {
    pub(super) fn start_activity(&mut self, s: SessionId) {
        if self.activity.len() < MAX_TABS {
            self.activity.entry(s.0).or_default();
        }
    }
    pub fn panel_available(&self, s: SessionId) -> bool {
        self.activity.contains_key(&s.0)
    }
    pub fn record_resource(&mut self, s: SessionId, url: &NetUrl, received: usize) {
        if !url.is_plain_loopback()
            && let Some(a) = self.activity.get_mut(&s.0)
        {
            let name = https(url);
            if a.begin(&name) {
                a.account(&name, 0, received);
            }
        }
    }
    pub fn network_panel(&self, s: SessionId) -> Option<NetworkPanel> {
        Some(self.activity.get(&s.0)?.panel.clone())
    }
    pub fn network_notice(&mut self, s: SessionId) -> bool {
        self.activity
            .get_mut(&s.0)
            .is_some_and(|a| std::mem::take(&mut a.notice))
    }
    pub fn blocked(&self, s: SessionId, url: &NetUrl) -> bool {
        !url.is_plain_loopback()
            && self
                .activity
                .get(&s.0)
                .is_some_and(|a| a.panel.origins.get(&https(url)).is_some_and(|r| r.blocked))
    }
    pub fn network_action(&mut self, s: SessionId, action: NetworkAction) -> bool {
        let Some(a) = self.activity.get_mut(&s.0) else {
            return false;
        };
        match action {
            NetworkAction::Clear => {
                a.panel.origins.retain(|_, r| r.blocked);
                for r in a.panel.origins.values_mut() {
                    *r = NetworkRow {
                        blocked: true,
                        ..Default::default()
                    }
                }
                a.panel.other = Default::default();
                a.panel.bytes = 0;
                a.notice = false;
            }
            NetworkAction::Threshold(limit) => {
                a.panel.threshold = limit.filter(|&n| n > 0);
                a.notice = false;
            }
            NetworkAction::Block(name, block) => {
                let Some(row) = a.panel.origins.get_mut(&name) else {
                    return false;
                };
                row.blocked = block;
                if block {
                    a.fetch.retain(|&id, dest| {
                        if *dest != name {
                            return true;
                        }
                        let _ = self.fetch_exec.cancel_fetch(s, FetchRequestId(id));
                        false
                    });
                    a.ws.retain(|&id, dest| {
                        if *dest != name {
                            return true;
                        }
                        let _ = self.ws_exec.close_ws(s, WsChannelId(id));
                        false
                    });
                }
            }
        }
        true
    }
}
