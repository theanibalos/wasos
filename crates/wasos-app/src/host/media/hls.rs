//! Perfil experimental. Sólo el host resuelve las listas. El auxiliar recibe
//! un MP4 independiente en memoria, nunca una URL ni instrucciones HLS.
use super::{
    Host, MEDIA_PLAYBACK_MAX_PENDING_AUDIO_BYTES, MediaError, MediaPlaybackSlot, MediaStreamState,
    MemoryMediaReader, streaming::RemoteStream,
};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};
use wasos_protocol::{
    FetchMethod, FetchPoll, FetchRequest, FetchRequestId, NavGeneration, NetUrl, SessionId,
};

const LIST: usize = 32 * 1024;
const SEGMENT: usize = 256 * 1024;
const WINDOW: usize = 32;
const BAD: MediaError = MediaError::InvalidConfig;
type Result<T> = std::result::Result<T, MediaError>;

pub(super) struct Playlist {
    lists: Vec<NetUrl>,
    queue: VecDeque<NetUrl>,
    map: Option<NetUrl>,
    init: Vec<u8>,
    pending: Option<(FetchRequestId, NetUrl, bool)>,
    next: Option<u64>,
    end: bool,
    refresh: Instant,
    stale: u8,
}

fn reference(base: &NetUrl, line: &str, suffix: &str) -> Result<NetUrl> {
    if line.len() > 1024
        || line.contains(['#', '\\'])
        || line.starts_with("//")
        || line.contains(char::is_whitespace)
    {
        return Err(BAD);
    }
    let raw = if line.starts_with("https://") {
        line.to_owned()
    } else {
        if line.contains(':') {
            return Err(BAD);
        }
        let dir = if line.starts_with('/') {
            ""
        } else {
            let path = base.path_and_query().split('?').next().ok_or(BAD)?;
            &path[..=path.rfind('/').ok_or(BAD)?]
        };
        format!("{}{dir}{line}", base.network_origin())
    };
    if raw.len() > 1024 || !raw.split('?').next().is_some_and(|p| p.ends_with(suffix)) {
        return Err(BAD);
    }
    NetUrl::parse_https(&raw).map_err(|_| BAD)
}

impl Playlist {
    pub(super) fn matches(&self, origin: Option<&str>) -> bool {
        origin.is_none_or(|o| {
            self.lists
                .iter()
                .chain(&self.queue)
                .chain(&self.map)
                .chain(self.pending.iter().map(|p| &p.1))
                .any(|url| url.network_origin() == o)
        })
    }
    pub(super) fn cancel(&self, h: &Host, s: SessionId) {
        if let Some((id, _, _)) = &self.pending {
            let _ = h.cancel_dynamic_fetch(s, *id);
        }
    }
    fn parse(&mut self, data: &[u8], validate: impl Fn(&NetUrl) -> Result<()>) -> Result<()> {
        if data.len() > LIST {
            return Err(BAD);
        }
        let mut lines = std::str::from_utf8(data).map_err(|_| BAD)?.lines();
        if lines.next() != Some("#EXTM3U") {
            return Err(BAD);
        }
        let base = self.lists.last().ok_or(BAD)?;
        let mut map = None;
        let mut seq = None;
        let mut target = None;
        let mut end = false;
        let mut count = 0;
        let mut variant = None;
        let mut queue = VecDeque::new();
        while let Some(line) = lines.next() {
            if line.is_empty() {
                continue;
            }
            if end || line.len() > 1024 {
                return Err(BAD);
            }
            if line == "#EXT-X-ENDLIST" {
                end = true;
            } else if let Some(v) = line.strip_prefix("#EXT-X-TARGETDURATION:") {
                if target.is_some() || count != 0 {
                    return Err(BAD);
                }
                target = Some(
                    v.parse::<u64>()
                        .ok()
                        .filter(|n| (1..=60).contains(n))
                        .ok_or(BAD)?,
                );
            } else if let Some(v) = line.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
                if seq.is_some() || count != 0 {
                    return Err(BAD);
                }
                seq = Some(v.parse::<u64>().map_err(|_| BAD)?);
            } else if let Some(value) = line.strip_prefix("#EXT-X-MAP:URI=") {
                if count != 0 || map.is_some() {
                    return Err(BAD);
                }
                let path = value
                    .strip_prefix('"')
                    .and_then(|v| v.strip_suffix('"'))
                    .filter(|v| !v.contains('"'))
                    .ok_or(BAD)?;
                let url = reference(base, path, ".mp4")?;
                validate(&url)?;
                map = Some(url);
            } else if line.starts_with("#EXT-X-VERSION:")
                || line == "#EXT-X-INDEPENDENT-SEGMENTS"
                || line == "#EXT-X-PLAYLIST-TYPE:VOD"
            {
                continue;
            } else {
                if count >= WINDOW {
                    return Err(BAD);
                }
                if line.starts_with("#EXT-X-STREAM-INF:") {
                    if self.lists.len() != 1
                        || self.next.is_some()
                        || !queue.is_empty()
                        || seq.is_some()
                        || target.is_some()
                    {
                        return Err(BAD);
                    }
                    let url = reference(base, lines.next().ok_or(BAD)?, ".m3u8")?;
                    if self.lists.contains(&url) {
                        return Err(BAD);
                    }
                    validate(&url)?;
                    variant.get_or_insert(url);
                } else if let Some(info) = line.strip_prefix("#EXTINF:") {
                    let d = info
                        .split_once(',')
                        .ok_or(BAD)?
                        .0
                        .parse::<f64>()
                        .map_err(|_| BAD)?;
                    if variant.is_some() || !(d > 0.0 && d <= 60.0) {
                        return Err(BAD);
                    }
                    let url = reference(
                        base,
                        lines.next().ok_or(BAD)?,
                        if map.is_some() { ".m4s" } else { ".mp4" },
                    )?;
                    validate(&url)?;
                    let index = seq.unwrap_or(0).checked_add(count as u64).ok_or(BAD)?;
                    if self.next.is_none_or(|n| index >= n) {
                        queue.push_back(url)
                    }
                } else {
                    return Err(MediaError::Unsupported);
                }
                count += 1;
            }
        }
        if let Some(url) = variant {
            if map.is_some() || end || seq.is_some() || target.is_some() {
                return Err(BAD);
            }
            self.lists.push(url);
            return Ok(());
        }
        if count == 0 || (!end && (seq.is_none() || target.is_none())) {
            return Err(BAD);
        }
        let first = seq.unwrap_or(0);
        let next = first.checked_add(count as u64).ok_or(BAD)?;
        if self.next.is_some_and(|n| first > n || next < n) {
            return Err(BAD);
        }
        self.stale = if queue.is_empty() && !end {
            self.stale + 1
        } else {
            0
        };
        if self.stale >= 3 {
            return Err(MediaError::Unavailable);
        }

        self.end = end;
        if self.next.is_some() && self.map != map {
            return Err(BAD);
        }
        self.map = map;
        self.next = Some(next);
        self.queue = queue;
        self.refresh = Instant::now() + Duration::from_secs(target.unwrap_or(1));
        Ok(())
    }

    fn step(&mut self, h: &Host, slot: &mut MediaPlaybackSlot) -> Result<()> {
        let s = slot.owner;
        let (origin, g) = h
            .current_nav_binding(s)
            .map_err(|_| MediaError::StaleGeneration)?;
        if g != slot.nav_generation || !h.public_enabled(s, g) {
            return Err(MediaError::WrongOwner);
        }
        let check = |url: &NetUrl| {
            if h.network_blocked(s, url) || url.host() == "localhost" {
                return Err(MediaError::WrongOwner);
            }
            wasos_protocol::FetchOriginPolicy::authorize_resource(&origin, url, true)
                .map_err(|_| MediaError::WrongOwner)
        };
        if let Some((id, url, list)) = &self.pending {
            check(url)?;
            let max = if *list || self.map.as_ref() == Some(url) {
                LIST
            } else {
                SEGMENT
            };
            let data = match h.poll_dynamic_fetch(s, *id, max).map_err(|_| BAD)? {
                FetchPoll::Pending => return Ok(()),
                FetchPoll::Ready {
                    status: 200, body, ..
                } if !body.is_empty() && body.len() <= max => body,
                _ => return Err(BAD),
            };
            let (_, url, list) = self.pending.take().ok_or(BAD)?;
            if list {
                return self.parse(&data, check);
            }
            if self.map.as_ref() == Some(&url) {
                if data.get(4..8) != Some(b"ftyp") {
                    return Err(BAD);
                }
                self.init = data;
                return Ok(());
            }
            let data = if self.map.is_some() {
                if self.init.is_empty()
                    || !matches!(data.get(4..8), Some(b"styp" | b"moof" | b"sidx"))
                {
                    return Err(BAD);
                }
                [self.init.as_slice(), data.as_slice()].concat()
            } else {
                data
            };
            if data.get(4..8) != Some(b"ftyp") {
                return Err(BAD);
            }
            let len = data.len() as u64;
            let (reader, cancel) = MemoryMediaReader::new(data);
            let path =
                Host::resolve_media_helper_path_with(None, std::env::current_exe().ok().as_deref());
            let media = h.media.borrow();
            let handle = media
                .as_ref()
                .ok_or(MediaError::Unavailable)?
                .1
                .spawn_stream_pump(
                    s,
                    path,
                    MEDIA_PLAYBACK_MAX_PENDING_AUDIO_BYTES,
                    cancel.as_atomic(),
                    Box::new(move || Ok((Box::new(reader), len))),
                )?;
            slot.remote = Some(std::rc::Rc::new(std::cell::RefCell::new(RemoteStream {
                destination: url.network_origin(),
                cancel,
                handle,
            })));
            return Ok(());
        }
        let (url, list) = if let Some(map) = &self.map
            && self.init.is_empty()
        {
            (map.clone(), false)
        } else if let Some(url) = self.queue.pop_front() {
            (url, false)
        } else if self.end {
            slot.state = MediaStreamState::Ended;
            return Ok(());
        } else if Instant::now() < self.refresh {
            return Ok(());
        } else {
            (self.lists.last().ok_or(BAD)?.clone(), true)
        };
        check(&url)?;
        let id = h
            .start_dynamic_fetch(
                s,
                FetchRequest::new(url.clone(), FetchMethod::Get, vec![], vec![]),
            )
            .map_err(|_| MediaError::Unavailable)?;
        self.pending = Some((id, url, list));
        Ok(())
    }
}

impl Host {
    pub(super) fn begin_playlist(
        &self,
        id: u64,
        s: SessionId,
        g: NavGeneration,
        raw: &str,
    ) -> Result<()> {
        if raw.len() > 1024 {
            return Err(BAD);
        }
        let root = NetUrl::parse_https(raw).map_err(|_| BAD)?;
        let mut pb = self.media_playback.borrow_mut();
        let slot = pb
            .slots
            .get_mut(&id)
            .filter(|slot| slot.owner == s && slot.nav_generation == g)
            .ok_or(BAD)?;
        slot.hls = Some(Box::new(Playlist {
            lists: vec![root],
            queue: VecDeque::new(),
            map: None,
            init: vec![],
            pending: None,
            next: None,
            end: false,
            refresh: Instant::now(),
            stale: 0,
        }));
        Ok(())
    }
    pub(super) fn advance_playlist(&self, id: u64, s: SessionId) -> bool {
        let mut pb = self.media_playback.borrow_mut();
        let Some(slot) = pb.slots.get_mut(&id) else {
            return true;
        };
        if slot.hls.is_none() {
            return false;
        }
        if slot.state == MediaStreamState::Failed || slot.paused {
            return true;
        }
        if slot.state == MediaStreamState::Ended {
            if slot.guest_lease.is_some() {
                return true;
            }
            self.release_outputs(slot);
            slot.remote = None;
            slot.fixture = None;
            slot.state = MediaStreamState::Opening;
            slot.generation = slot.generation.next();
            slot.last_presented_pts_ms = None;
            slot.last_leased_pts_ms = None;
            slot.position_ms = 0;
            slot.clock_ms = 0;
            slot.duration_ms = None;
        }
        if slot.remote.is_some() {
            return false;
        }
        let Some(mut list) = slot.hls.take() else {
            return true;
        };
        if list.step(self, slot).is_err() {
            list.cancel(self, s);
            slot.state = MediaStreamState::Failed;
        } else if slot.state != MediaStreamState::Ended {
            slot.hls = Some(list)
        }
        true
    }
}
