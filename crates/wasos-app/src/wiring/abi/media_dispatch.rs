use super::*;

impl ProcessBridgeDispatcher<'_, '_, '_, '_, '_, '_, '_, '_, '_, '_, '_> {
    pub(super) fn dispatch_media(
        &mut self,
        owner: wasos_protocol::SessionId,
        op: u16,
        payload: &[u8],
    ) -> Option<wasos_worker::abi_ipc::AbiBridgeOutcome> {
        use wasos_protocol::{FileHandle, MediaFrameLeaseId, MediaGeneration};
        use wasos_worker::abi_ipc::{
            AbiBridgeOutcome, OP_BRIDGE_MEDIA_CLOSE, OP_BRIDGE_MEDIA_DECODE_IMAGE,
            OP_BRIDGE_MEDIA_INFO, OP_BRIDGE_MEDIA_OPEN, OP_BRIDGE_MEDIA_OPEN_FILE,
            OP_BRIDGE_MEDIA_OPEN_URL, OP_BRIDGE_MEDIA_POLL_FRAME, OP_BRIDGE_MEDIA_RELEASE_FRAME,
            OP_BRIDGE_MEDIA_SEEK, OP_BRIDGE_MEDIA_SET_PAUSED, OP_BRIDGE_MEDIA_SET_VOLUME,
            OP_BRIDGE_MEDIA_VIDEO_PLANES, encode_media_error,
        };
        Some(match op {
            OP_BRIDGE_MEDIA_OPEN => {
                if payload.len() != 8 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.media.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let src = u64::from_le_bytes(payload[0..8].try_into().unwrap());
                match bridge.open(owner, src) {
                    Ok(h) => {
                        self.tracked.media_handles.push(h);
                        let mut out = Vec::with_capacity(9);
                        out.push(1);
                        out.extend_from_slice(&h.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_media_error(err)]),
                }
            }
            OP_BRIDGE_MEDIA_OPEN_FILE => {
                if payload.len() != 16 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.media.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let file = FileHandle {
                    id: u64::from_le_bytes(payload[0..8].try_into().unwrap()),
                    generation: u64::from_le_bytes(payload[8..16].try_into().unwrap()),
                };
                match bridge.open_file(owner, file) {
                    Ok(h) => {
                        self.tracked.media_handles.push(h);
                        let mut out = Vec::with_capacity(9);
                        out.push(1);
                        out.extend_from_slice(&h.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_media_error(err)]),
                }
            }
            OP_BRIDGE_MEDIA_OPEN_URL => {
                let Ok(url) = core::str::from_utf8(payload) else {
                    return Some(AbiBridgeOutcome::InvalidInput);
                };
                let Some(bridge) = self.media.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                match bridge.open_url(owner, url) {
                    Ok(h) => {
                        self.tracked.media_handles.push(h);
                        let mut out = Vec::with_capacity(9);
                        out.push(1);
                        out.extend_from_slice(&h.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_media_error(err)]),
                }
            }
            OP_BRIDGE_MEDIA_DECODE_IMAGE => {
                if payload.len() <= 8 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let max_w = u32::from_le_bytes(payload[0..4].try_into().unwrap());
                let max_h = u32::from_le_bytes(payload[4..8].try_into().unwrap());
                let encoded = &payload[8..];
                let Some(bridge) = self.media.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                match bridge.decode_image(owner, encoded, max_w, max_h) {
                    Ok((w, h, rgba)) => {
                        let mut out = Vec::with_capacity(13 + rgba.len());
                        out.push(1);
                        out.extend_from_slice(&w.to_le_bytes());
                        out.extend_from_slice(&h.to_le_bytes());
                        out.extend_from_slice(&(rgba.len() as u32).to_le_bytes());
                        out.extend_from_slice(&rgba);
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_media_error(err)]),
                }
            }
            OP_BRIDGE_MEDIA_INFO => {
                if payload.len() != 8 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.media.as_deref() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let h = u64::from_le_bytes(payload[0..8].try_into().unwrap());
                match bridge.info(owner, h) {
                    Ok(info) => {
                        let enc = info.encode();
                        let mut out = Vec::with_capacity(1 + enc.len());
                        out.push(1);
                        out.extend_from_slice(&enc);
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_media_error(err)]),
                }
            }
            OP_BRIDGE_MEDIA_VIDEO_PLANES => {
                if payload.len() != 8 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.media.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let h = u64::from_le_bytes(payload[0..8].try_into().unwrap());
                if owner != self.tracked.owner || !self.tracked.media_handles.contains(&h) {
                    return Some(AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_media_error(wasos_protocol::MediaError::WrongOwner),
                    ]));
                }
                match bridge.video_planes(owner, h) {
                    Ok(None) => AbiBridgeOutcome::Ok(vec![0]),
                    Ok(Some(planes)) => {
                        self.tracked.video_planes.insert(
                            h,
                            [planes.y_handle, planes.u_handle, planes.v_handle]
                                .map(wasos_protocol::GpuHandle),
                        );
                        let enc = planes.encode();
                        let mut out = Vec::with_capacity(1 + enc.len());
                        out.push(1);
                        out.extend_from_slice(&enc);
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_media_error(err)]),
                }
            }
            OP_BRIDGE_MEDIA_SET_PAUSED => {
                if payload.len() != 9 || (payload[8] != 0 && payload[8] != 1) {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.media.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let h = u64::from_le_bytes(payload[0..8].try_into().unwrap());
                match bridge.set_paused(owner, h, payload[8] == 1) {
                    Ok(()) => AbiBridgeOutcome::Ok(vec![1]),
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_media_error(err)]),
                }
            }
            OP_BRIDGE_MEDIA_SET_VOLUME => {
                if payload.len() != 9 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.media.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let h = u64::from_le_bytes(payload[0..8].try_into().unwrap());
                match bridge.set_volume(owner, h, payload[8]) {
                    Ok(()) => AbiBridgeOutcome::Ok(vec![1]),
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_media_error(err)]),
                }
            }
            OP_BRIDGE_MEDIA_SEEK => {
                if payload.len() != 16 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.media.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let h = u64::from_le_bytes(payload[0..8].try_into().unwrap());
                let pos_ms = u64::from_le_bytes(payload[8..16].try_into().unwrap());
                match bridge.seek(owner, h, pos_ms) {
                    Ok(gen_id) => {
                        let mut out = Vec::with_capacity(9);
                        out.push(1);
                        out.extend_from_slice(&gen_id.0.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_media_error(err)]),
                }
            }
            OP_BRIDGE_MEDIA_POLL_FRAME => {
                if payload.len() != 8 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.media.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let h = u64::from_le_bytes(payload[0..8].try_into().unwrap());
                match bridge.poll_frame(owner, h) {
                    Ok(meta) => {
                        let enc = meta.encode();
                        let mut out = Vec::with_capacity(1 + enc.len());
                        out.push(1);
                        out.extend_from_slice(&enc);
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_media_error(err)]),
                }
            }
            OP_BRIDGE_MEDIA_RELEASE_FRAME => {
                if payload.len() != 24 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.media.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let h = u64::from_le_bytes(payload[0..8].try_into().unwrap());
                let lease =
                    MediaFrameLeaseId(u64::from_le_bytes(payload[8..16].try_into().unwrap()));
                let gen_id =
                    MediaGeneration(u64::from_le_bytes(payload[16..24].try_into().unwrap()));
                match bridge.release_frame(owner, h, lease, gen_id) {
                    Ok(()) => AbiBridgeOutcome::Ok(vec![1]),
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_media_error(err)]),
                }
            }
            OP_BRIDGE_MEDIA_CLOSE => {
                if payload.len() != 8 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.media.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let h = u64::from_le_bytes(payload[0..8].try_into().unwrap());
                if owner != self.tracked.owner || !self.tracked.media_handles.contains(&h) {
                    return Some(AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_media_error(wasos_protocol::MediaError::WrongOwner),
                    ]));
                }
                self.tracked.media_handles.retain(|&m| m != h);
                if let Some(closed) = self.tracked.video_planes.remove(&h) {
                    // Varios tokens pueden referirse a la misma reproducción.
                    self.tracked
                        .video_planes
                        .retain(|_, planes| *planes != closed);
                }
                match bridge.close(owner, h) {
                    Ok(()) => AbiBridgeOutcome::Ok(vec![1]),
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_media_error(err)]),
                }
            }
            _ => return None,
        })
    }
}
