//! La sesión autoriza el origen antes de resolverlo. El trabajo de reproducción
//! y el avance por crédito viven en `wasos-media`; el host conserva la cancelación.
use super::http_range::HttpRangeSource;
use super::{
    AudioFramePoll, MEDIA_PLAYBACK_MAX_PENDING_AUDIO_BYTES, MediaStreamHandle, OpenedStreamMeta,
    VideoFramePoll,
};
use crate::Host;
use wasos_protocol::{
    EgressMode, FetchOriginPolicy, MediaError, NavGeneration, NetUrl, SessionId, VerifiedOrigin,
};

#[cfg(test)]
fn authorize(origin: &VerifiedOrigin, mode: EgressMode, raw: &str) -> Result<NetUrl, MediaError> {
    authorize_url(false, origin, mode, raw)
}
pub(super) fn authorize_url(
    public: bool,
    origin: &VerifiedOrigin,
    mode: EgressMode,
    raw: &str,
) -> Result<NetUrl, MediaError> {
    if mode.is_airgap() || raw.len() > 2048 {
        return Err(MediaError::WrongOwner);
    }
    let url = NetUrl::parse_https_or_loopback_http(raw).map_err(|_| MediaError::InvalidConfig)?;
    if mode == EgressMode::LoopbackOnly && !crate::host::net::is_strict_loopback_net_url(&url) {
        return Err(MediaError::WrongOwner);
    }
    FetchOriginPolicy::authorize_resource(origin, &url, public)
        .map_err(|_| MediaError::WrongOwner)?;
    Ok(url)
}

pub(super) struct RemoteStream {
    pub(super) destination: String,
    pub(super) cancel: super::MediaReaderCancel,
    pub(super) handle: Box<dyn MediaStreamHandle>,
}

impl Drop for RemoteStream {
    fn drop(&mut self) {
        self.cancel.revoke();
        self.handle.cancel();
    }
}

impl RemoteStream {
    pub(super) fn ready(&self) -> Result<Option<OpenedStreamMeta>, MediaError> {
        self.handle.try_ready()
    }

    pub(super) fn seek(&mut self, ms: u64) {
        self.handle.request_seek(ms);
    }

    pub(super) fn poll(
        &mut self,
        video_slots: usize,
        audio_bytes: usize,
    ) -> Result<(Option<VideoFramePoll>, Vec<AudioFramePoll>), MediaError> {
        self.handle.poll(video_slots, audio_bytes)
    }
}

impl Host {
    pub fn open_authorized_file_media_reader(
        &self,
        session: SessionId,
        nav_gen: NavGeneration,
        file_handle: wasos_protocol::FileHandle,
    ) -> Result<(super::FileMediaReader, super::MediaReaderCancel), MediaError> {
        let (file, len) = self
            .open_fs_pinned_read_for_nav(session, nav_gen, file_handle)
            .map_err(|_| MediaError::WrongOwner)?;
        if len == 0 {
            return Err(MediaError::InvalidRange);
        }
        Ok(super::FileMediaReader::new(file, len))
    }

    pub fn open_authorized_url_media_reader(
        &self,
        session: SessionId,
        nav_gen: NavGeneration,
        raw: &str,
    ) -> Result<(Box<dyn super::MediaRangeReader>, super::MediaReaderCancel), MediaError> {
        let (origin, current) = self
            .current_nav_binding(session)
            .map_err(|_| MediaError::StaleGeneration)?;
        if current != nav_gen || self.net.borrow().is_none() {
            return Err(MediaError::StaleGeneration);
        }
        self.media_check_source_format(raw)?;
        let url = authorize_url(
            self.public_enabled(session, current),
            &origin,
            self.session_egress_mode(session),
            raw,
        )?;
        let opener = self.prepare_authorized_range_opener(session, origin, url.clone())?;
        let cancel = super::MediaReaderCancel::new();
        if self.network_panel_available(session) {
            let mut pb = self.media_playback.borrow_mut();
            pb.direct_readers
                .retain(|(_, _, weak)| weak.strong_count() > 0);
            if pb.direct_readers.len() >= 64 {
                return Err(MediaError::Unavailable);
            }
            pb.direct_readers.push((
                session,
                url.network_origin(),
                std::sync::Arc::downgrade(&cancel.as_atomic()),
            ));
        }
        let (source, _) = HttpRangeSource::open(opener, cancel.as_atomic())?;
        Ok((Box::new(source), cancel))
    }

    pub(super) fn open_url_into_slot(
        &self,
        id: u64,
        session: SessionId,
        generation: NavGeneration,
        raw: &str,
    ) -> Result<(), MediaError> {
        let (origin, current) = self
            .current_nav_binding(session)
            .map_err(|_| MediaError::StaleGeneration)?;
        if current != generation || self.net.borrow().is_none() {
            return Err(MediaError::StaleGeneration);
        }
        if raw.split('?').next().is_some_and(|p| p.ends_with(".m3u8"))
            && self.public_enabled(session, current)
        {
            return self.begin_playlist(id, session, generation, raw);
        }
        self.media_check_source_format(raw)?;
        let url = authorize_url(
            self.public_enabled(session, current),
            &origin,
            self.session_egress_mode(session),
            raw,
        )?;
        let opener = self.prepare_authorized_range_opener(session, origin, url.clone())?;
        let cancel = super::MediaReaderCancel::new();
        let stopped = cancel.as_atomic();
        let helper_fallback =
            Host::resolve_media_helper_path_with(None, std::env::current_exe().ok().as_deref());
        let handle = {
            let media = self.media.borrow();
            let (_, backend) = media.as_ref().ok_or(MediaError::Unavailable)?;
            backend.spawn_stream_pump(
                session,
                helper_fallback,
                MEDIA_PLAYBACK_MAX_PENDING_AUDIO_BYTES,
                stopped.clone(),
                Box::new(move || {
                    let (source, len) = HttpRangeSource::open(opener, stopped)?;
                    Ok((Box::new(source) as Box<dyn super::MediaRangeReader>, len))
                }),
            )?
        };
        let mut playback = self.media_playback.borrow_mut();
        let slot = playback
            .slots
            .get_mut(&id)
            .filter(|s| s.owner == session && s.nav_generation == generation)
            .ok_or(MediaError::StaleGeneration)?;
        slot.remote = Some(std::rc::Rc::new(std::cell::RefCell::new(RemoteStream {
            destination: url.network_origin(),
            cancel,
            handle,
        })));
        Ok(())
    }

    pub(in crate::host) fn revoke_streams(&self, owner: Option<SessionId>) {
        self.revoke_remote_origin(owner, None);
    }

    pub(in crate::host) fn revoke_remote_origin(
        &self,
        owner: Option<SessionId>,
        origin: Option<&str>,
    ) {
        let mut pb = self.media_playback.borrow_mut();
        pb.revoke_readers(owner, origin);
        let matches = |s: SessionId, dest: &str| {
            owner.is_none_or(|id| id == s) && origin.is_none_or(|o| o == dest)
        };
        let mut ids = Vec::new();
        pb.dirty_url_opens.retain(|(id, s, _, raw)| {
            if owner.is_none_or(|o| o == *s)
                && origin.is_none_or(|o| {
                    NetUrl::parse_https(raw).is_ok_and(|url| url.network_origin() == o)
                })
            {
                ids.push(*id);
                false
            } else {
                true
            }
        });
        ids.extend(
            pb.slots
                .iter()
                .filter(|(_, s)| {
                    s.hls.as_ref().is_some_and(|list| {
                        owner.is_none_or(|o| o == s.owner) && list.matches(origin)
                    }) || s
                        .remote
                        .as_ref()
                        .is_some_and(|r| matches(s.owner, &r.borrow().destination))
                })
                .map(|(&id, _)| id),
        );
        pb.open_handles.retain(|_, (_, id)| !ids.contains(id));
        let slots: Vec<_> = ids
            .into_iter()
            .filter_map(|id| pb.slots.remove(&id))
            .collect();
        drop(pb);
        for slot in slots {
            self.release_playback_resources(slot);
        }
    }
}

impl super::MediaPlaybackState {
    pub(super) fn revoke_readers(&mut self, owner: Option<SessionId>, origin: Option<&str>) {
        self.direct_readers.retain(|(s, dest, weak)| {
            let Some(flag) = weak.upgrade() else {
                return false;
            };
            if owner.is_none_or(|o| o == *s) && origin.is_none_or(|o| o == dest) {
                flag.store(true, std::sync::atomic::Ordering::Release);
                false
            } else {
                true
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stream_same_origin() {
        let origin = VerifiedOrigin::http_loopback("127.0.0.1", Some(8765)).unwrap();
        assert!(
            authorize(
                &origin,
                EgressMode::LoopbackOnly,
                "http://127.0.0.1:8765/video.mp4"
            )
            .is_ok()
        );
        let public = VerifiedOrigin::https("example.com", None).unwrap();
        assert!(authorize(&public, EgressMode::Standard, "https://example.com/v.mp4").is_ok());
    }
    #[test]
    fn stream_rejects_egress_and_cross_origin() {
        let origin = VerifiedOrigin::http_loopback("127.0.0.1", Some(8765)).unwrap();
        let public = VerifiedOrigin::https("example.com", None).unwrap();
        let local = "http://127.0.0.1:8765/video.mp4";
        assert!(authorize(&origin, EgressMode::Airgap, local).is_err());
        assert!(authorize(&public, EgressMode::Standard, local).is_err());
        assert!(
            authorize(
                &public,
                EgressMode::LoopbackOnly,
                "https://example.com/v.mp4"
            )
            .is_err()
        );
        assert!(authorize(&origin, EgressMode::Standard, "http://127.0.0.1:8766/x").is_err());
    }
}
