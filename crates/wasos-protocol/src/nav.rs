use crate::shell::{VerifiedOrigin, is_disallowed_format_or_control};

pub const MAX_ROUTE_LEN: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavMode {
    Push,
    Replace,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct NavGeneration(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavError {
    InvalidRoute,
    OriginSpoofAttempt,
    HistoryLimitReached,
    StaleGeneration,
    SessionNotFound,
    InvalidLimits,
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppRoute {
    path: String,
    query: Option<String>,
    fragment: Option<String>,
}

impl AppRoute {
    pub fn parse(raw: &str) -> Result<Self, NavError> {
        if raw.is_empty()
            || raw.len() > MAX_ROUTE_LEN
            || raw.chars().any(|c| {
                c.is_control()
                    || c.is_whitespace()
                    || is_disallowed_format_or_control(c)
                    || c == '\\'
            })
        {
            return Err(NavError::InvalidRoute);
        }
        if raw.contains("://") || raw.starts_with("//") {
            return Err(NavError::OriginSpoofAttempt);
        }

        let (before_frag, fragment) = match raw.split_once('#') {
            Some((head, frag)) => (head, Some(frag.to_owned())),
            None => (raw, None),
        };
        let (path, query) = match before_frag.split_once('?') {
            Some((p, q)) => (p, Some(q.to_owned())),
            None => (before_frag, None),
        };

        if !path.starts_with('/') {
            return if path.contains(':') {
                Err(NavError::OriginSpoofAttempt)
            } else {
                Err(NavError::InvalidRoute)
            };
        }
        if path.contains('@') || path.contains(':') {
            return Err(NavError::OriginSpoofAttempt);
        }
        if path.contains("//") {
            return Err(NavError::InvalidRoute);
        }
        let lower_path = path.to_ascii_lowercase();
        if lower_path.contains("%2e") || lower_path.contains("%2f") || lower_path.contains("%5c") {
            return Err(NavError::InvalidRoute);
        }
        for seg in path.split('/').skip(1) {
            if seg == "." || seg == ".." {
                return Err(NavError::InvalidRoute);
            }
        }

        Ok(Self {
            path: path.to_owned(),
            query,
            fragment,
        })
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn query(&self) -> Option<&str> {
        self.query.as_deref()
    }

    pub fn fragment(&self) -> Option<&str> {
        self.fragment.as_deref()
    }

    pub fn as_relative_url(&self) -> String {
        let mut out = self.path.clone();
        if let Some(q) = &self.query {
            out.push('?');
            out.push_str(q);
        }
        if let Some(f) = &self.fragment {
            out.push('#');
            out.push_str(f);
        }
        out
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryEntry {
    pub origin: VerifiedOrigin,
    pub route: AppRoute,
    pub generation: NavGeneration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NavLimits {
    pub max_history_per_session: usize,
    pub max_sessions: usize,
}

impl NavLimits {
    pub const fn new(
        max_history_per_session: usize,
        max_sessions: usize,
    ) -> Result<Self, NavError> {
        if max_history_per_session == 0 || max_sessions == 0 {
            return Err(NavError::InvalidLimits);
        }
        Ok(Self {
            max_history_per_session,
            max_sessions,
        })
    }
}

impl Default for NavLimits {
    fn default() -> Self {
        Self {
            max_history_per_session: 64,
            max_sessions: 32,
        }
    }
}
