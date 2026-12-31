use super::*;

pub(super) struct ChildMediaBridge<'a, R: Read, W: Write>(pub(super) &'a ChildIpcBus<'a, R, W>);

impl<R: Read, W: Write> MediaAbiBridge for ChildMediaBridge<'_, R, W> {
    fn open(&mut self, _session: SessionId, source_handle: u64) -> Result<u64, MediaError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_MEDIA_OPEN, source_handle.to_le_bytes().to_vec())
            .map_err(|_| MediaError::Crashed)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 9 && data[0] == 1 => Ok(
                u64::from_le_bytes(data[1..9].try_into().map_err(|_| MediaError::Crashed)?),
            ),
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_media_error(data[1]).unwrap_or(MediaError::Crashed))
            }
            AbiBridgeOutcome::Unavailable => Err(MediaError::Unavailable),
            AbiBridgeOutcome::Denied => Err(MediaError::WrongOwner),
            _ => Err(MediaError::Crashed),
        }
    }

    fn open_file(&mut self, _session: SessionId, file: FileHandle) -> Result<u64, MediaError> {
        let mut payload = Vec::with_capacity(16);
        payload.extend_from_slice(&file.id.to_le_bytes());
        payload.extend_from_slice(&file.generation.to_le_bytes());
        match self
            .0
            .rpc_call(OP_BRIDGE_MEDIA_OPEN_FILE, payload)
            .map_err(|_| MediaError::Crashed)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 9 && data[0] == 1 => Ok(
                u64::from_le_bytes(data[1..9].try_into().map_err(|_| MediaError::Crashed)?),
            ),
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_media_error(data[1]).unwrap_or(MediaError::Crashed))
            }
            AbiBridgeOutcome::Unavailable => Err(MediaError::Unavailable),
            AbiBridgeOutcome::Denied => Err(MediaError::WrongOwner),
            _ => Err(MediaError::Crashed),
        }
    }

    fn open_url(&mut self, _session: SessionId, url: &str) -> Result<u64, MediaError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_MEDIA_OPEN_URL, url.as_bytes().to_vec())
            .map_err(|_| MediaError::Crashed)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 9 && data[0] == 1 => Ok(
                u64::from_le_bytes(data[1..9].try_into().map_err(|_| MediaError::Crashed)?),
            ),
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_media_error(data[1]).unwrap_or(MediaError::Crashed))
            }
            AbiBridgeOutcome::Unavailable => Err(MediaError::Unavailable),
            AbiBridgeOutcome::Denied => Err(MediaError::WrongOwner),
            _ => Err(MediaError::Crashed),
        }
    }

    fn decode_image(
        &mut self,
        _session: SessionId,
        encoded: &[u8],
        max_width: u32,
        max_height: u32,
    ) -> Result<(u32, u32, Vec<u8>), MediaError> {
        let mut payload = Vec::with_capacity(8 + encoded.len());
        payload.extend_from_slice(&max_width.to_le_bytes());
        payload.extend_from_slice(&max_height.to_le_bytes());
        payload.extend_from_slice(encoded);
        match self
            .0
            .rpc_call(OP_BRIDGE_MEDIA_DECODE_IMAGE, payload)
            .map_err(|_| MediaError::Crashed)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() >= 13 && data[0] == 1 => {
                let w = u32::from_le_bytes(data[1..5].try_into().map_err(|_| MediaError::Crashed)?);
                let h = u32::from_le_bytes(data[5..9].try_into().map_err(|_| MediaError::Crashed)?);
                let len =
                    u32::from_le_bytes(data[9..13].try_into().map_err(|_| MediaError::Crashed)?)
                        as usize;
                if data.len() != 13 + len {
                    return Err(MediaError::InvalidPacket);
                }
                Ok((w, h, data[13..].to_vec()))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_media_error(data[1]).unwrap_or(MediaError::Crashed))
            }
            AbiBridgeOutcome::Unavailable => Err(MediaError::Unavailable),
            AbiBridgeOutcome::Denied => Err(MediaError::WrongOwner),
            _ => Err(MediaError::Crashed),
        }
    }

    fn info(&self, _session: SessionId, handle: u64) -> Result<MediaAbiInfo, MediaError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_MEDIA_INFO, handle.to_le_bytes().to_vec())
            .map_err(|_| MediaError::Crashed)?
        {
            AbiBridgeOutcome::Ok(data)
                if data.len() == 1 + MEDIA_ABI_INFO_BYTES && data[0] == 1 =>
            {
                let raw: &[u8; MEDIA_ABI_INFO_BYTES] =
                    data[1..].try_into().map_err(|_| MediaError::Crashed)?;
                MediaAbiInfo::decode(raw)
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_media_error(data[1]).unwrap_or(MediaError::Crashed))
            }
            AbiBridgeOutcome::Unavailable => Err(MediaError::Unavailable),
            AbiBridgeOutcome::Denied => Err(MediaError::WrongOwner),
            _ => Err(MediaError::Crashed),
        }
    }

    fn video_planes(
        &mut self,
        _session: SessionId,
        handle: u64,
    ) -> Result<Option<MediaAbiVideoPlanes>, MediaError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_MEDIA_VIDEO_PLANES, handle.to_le_bytes().to_vec())
            .map_err(|_| MediaError::Crashed)?
        {
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [0] => Ok(None),
            AbiBridgeOutcome::Ok(data)
                if data.len() == 1 + MEDIA_ABI_VIDEO_PLANES_BYTES && data[0] == 1 =>
            {
                let raw: &[u8; MEDIA_ABI_VIDEO_PLANES_BYTES] =
                    data[1..].try_into().map_err(|_| MediaError::Crashed)?;
                MediaAbiVideoPlanes::decode(raw).map(Some)
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_media_error(data[1]).unwrap_or(MediaError::Crashed))
            }
            AbiBridgeOutcome::Unavailable => Err(MediaError::Unavailable),
            AbiBridgeOutcome::Denied => Err(MediaError::WrongOwner),
            _ => Err(MediaError::Crashed),
        }
    }

    fn set_paused(
        &mut self,
        _session: SessionId,
        handle: u64,
        paused: bool,
    ) -> Result<(), MediaError> {
        let mut payload = Vec::with_capacity(9);
        payload.extend_from_slice(&handle.to_le_bytes());
        payload.push(u8::from(paused));
        match self
            .0
            .rpc_call(OP_BRIDGE_MEDIA_SET_PAUSED, payload)
            .map_err(|_| MediaError::Crashed)?
        {
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [1] => Ok(()),
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_media_error(data[1]).unwrap_or(MediaError::Crashed))
            }
            AbiBridgeOutcome::Unavailable => Err(MediaError::Unavailable),
            AbiBridgeOutcome::Denied => Err(MediaError::WrongOwner),
            _ => Err(MediaError::Crashed),
        }
    }

    fn set_volume(
        &mut self,
        _session: SessionId,
        handle: u64,
        volume_pct: u8,
    ) -> Result<(), MediaError> {
        let mut payload = Vec::with_capacity(9);
        payload.extend_from_slice(&handle.to_le_bytes());
        payload.push(volume_pct);
        match self
            .0
            .rpc_call(OP_BRIDGE_MEDIA_SET_VOLUME, payload)
            .map_err(|_| MediaError::Crashed)?
        {
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [1] => Ok(()),
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_media_error(data[1]).unwrap_or(MediaError::Crashed))
            }
            AbiBridgeOutcome::Unavailable => Err(MediaError::Unavailable),
            AbiBridgeOutcome::Denied => Err(MediaError::WrongOwner),
            _ => Err(MediaError::Crashed),
        }
    }

    fn seek(
        &mut self,
        _session: SessionId,
        handle: u64,
        position_ms: u64,
    ) -> Result<MediaGeneration, MediaError> {
        let mut payload = Vec::with_capacity(16);
        payload.extend_from_slice(&handle.to_le_bytes());
        payload.extend_from_slice(&position_ms.to_le_bytes());
        match self
            .0
            .rpc_call(OP_BRIDGE_MEDIA_SEEK, payload)
            .map_err(|_| MediaError::Crashed)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 9 && data[0] == 1 => {
                let gen_u64 =
                    u64::from_le_bytes(data[1..9].try_into().map_err(|_| MediaError::Crashed)?);
                Ok(MediaGeneration(gen_u64))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_media_error(data[1]).unwrap_or(MediaError::Crashed))
            }
            AbiBridgeOutcome::Unavailable => Err(MediaError::Unavailable),
            AbiBridgeOutcome::Denied => Err(MediaError::WrongOwner),
            _ => Err(MediaError::Crashed),
        }
    }

    fn poll_frame(
        &mut self,
        _session: SessionId,
        handle: u64,
    ) -> Result<MediaAbiFrameMeta, MediaError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_MEDIA_POLL_FRAME, handle.to_le_bytes().to_vec())
            .map_err(|_| MediaError::Crashed)?
        {
            AbiBridgeOutcome::Ok(data)
                if data.len() == 1 + MEDIA_ABI_FRAME_META_BYTES && data[0] == 1 =>
            {
                let raw: &[u8; MEDIA_ABI_FRAME_META_BYTES] =
                    data[1..].try_into().map_err(|_| MediaError::Crashed)?;
                MediaAbiFrameMeta::decode(raw)
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_media_error(data[1]).unwrap_or(MediaError::Crashed))
            }
            AbiBridgeOutcome::Unavailable => Err(MediaError::Unavailable),
            AbiBridgeOutcome::Denied => Err(MediaError::WrongOwner),
            _ => Err(MediaError::Crashed),
        }
    }

    fn release_frame(
        &mut self,
        _session: SessionId,
        handle: u64,
        lease_id: MediaFrameLeaseId,
        generation: MediaGeneration,
    ) -> Result<(), MediaError> {
        let mut payload = Vec::with_capacity(24);
        payload.extend_from_slice(&handle.to_le_bytes());
        payload.extend_from_slice(&lease_id.0.to_le_bytes());
        payload.extend_from_slice(&generation.0.to_le_bytes());
        match self
            .0
            .rpc_call(OP_BRIDGE_MEDIA_RELEASE_FRAME, payload)
            .map_err(|_| MediaError::Crashed)?
        {
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [1] => Ok(()),
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_media_error(data[1]).unwrap_or(MediaError::Crashed))
            }
            AbiBridgeOutcome::Unavailable => Err(MediaError::Unavailable),
            AbiBridgeOutcome::Denied => Err(MediaError::WrongOwner),
            _ => Err(MediaError::Crashed),
        }
    }

    fn close(&mut self, _session: SessionId, handle: u64) -> Result<(), MediaError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_MEDIA_CLOSE, handle.to_le_bytes().to_vec())
            .map_err(|_| MediaError::Crashed)?
        {
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [1] => Ok(()),
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_media_error(data[1]).unwrap_or(MediaError::Crashed))
            }
            AbiBridgeOutcome::Unavailable => Err(MediaError::Unavailable),
            AbiBridgeOutcome::Denied => Err(MediaError::WrongOwner),
            _ => Err(MediaError::Crashed),
        }
    }
}
