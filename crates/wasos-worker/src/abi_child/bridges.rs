use super::*;

pub(super) struct ChildResourceBridge<'a, R: Read, W: Write>(pub(super) &'a ChildIpcBus<'a, R, W>);

impl<R: Read, W: Write> ResourceBridge for ChildResourceBridge<'_, R, W> {
    fn resource_info(
        &self,
        _session: SessionId,
        index: usize,
    ) -> Result<Option<AbiResourceInfo>, BlockError> {
        let idx = u32::try_from(index).map_err(|_| BlockError::InvalidRange)?;
        match self
            .0
            .rpc_call(OP_BRIDGE_RESOURCE_INFO, idx.to_le_bytes().to_vec())
            .map_err(|_| BlockError::TransportFailed)?
        {
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [0] => Ok(None),
            AbiBridgeOutcome::Ok(data)
                if data.len() == 1 + ABI_RESOURCE_INFO_BYTES && data[0] == 1 =>
            {
                let raw: &[u8; ABI_RESOURCE_INFO_BYTES] = data[1..]
                    .try_into()
                    .map_err(|_| BlockError::TransportFailed)?;
                AbiResourceInfo::decode(raw)
                    .map(Some)
                    .map_err(|_| BlockError::TransportFailed)
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_block_error(data[1]).unwrap_or(BlockError::TransportFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(BlockError::Unavailable),
            AbiBridgeOutcome::Denied => Err(BlockError::WrongOwner),
            AbiBridgeOutcome::InvalidInput => Err(BlockError::InvalidRange),
            _ => Err(BlockError::TransportFailed),
        }
    }

    fn start_read(
        &mut self,
        _session: SessionId,
        resource: ResourceId,
        range: ByteRange,
    ) -> Result<ReadRequestId, BlockError> {
        let mut payload = Vec::with_capacity(24);
        payload.extend_from_slice(&resource.0.to_le_bytes());
        payload.extend_from_slice(&range.start.to_le_bytes());
        payload.extend_from_slice(&range.end.to_le_bytes());
        match self
            .0
            .rpc_call(OP_BRIDGE_RESOURCE_READ_START, payload)
            .map_err(|_| BlockError::TransportFailed)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 9 && data[0] == 1 => {
                let id = u64::from_le_bytes(
                    data[1..9]
                        .try_into()
                        .map_err(|_| BlockError::TransportFailed)?,
                );
                Ok(ReadRequestId(id))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_block_error(data[1]).unwrap_or(BlockError::TransportFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(BlockError::Unavailable),
            AbiBridgeOutcome::Denied => Err(BlockError::WrongOwner),
            AbiBridgeOutcome::InvalidInput => Err(BlockError::InvalidRange),
            _ => Err(BlockError::TransportFailed),
        }
    }

    fn poll_read(
        &mut self,
        _session: SessionId,
        request: ReadRequestId,
        max_len: usize,
    ) -> Result<ReadPoll, BlockError> {
        let cap = u32::try_from(max_len).unwrap_or(u32::MAX);
        let mut payload = Vec::with_capacity(12);
        payload.extend_from_slice(&request.0.to_le_bytes());
        payload.extend_from_slice(&cap.to_le_bytes());
        match self
            .0
            .rpc_call(OP_BRIDGE_RESOURCE_READ_POLL, payload)
            .map_err(|_| BlockError::TransportFailed)?
        {
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [0] => Ok(ReadPoll::Pending),
            AbiBridgeOutcome::Ok(data) if !data.is_empty() && data[0] == 1 => {
                let bytes = data[1..].to_vec();
                if bytes.len() > max_len {
                    return Err(BlockError::SizeMismatch);
                }
                Ok(ReadPoll::Ready(bytes))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_block_error(data[1]).unwrap_or(BlockError::TransportFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(BlockError::Unavailable),
            AbiBridgeOutcome::Denied => Err(BlockError::WrongOwner),
            AbiBridgeOutcome::InvalidInput => Err(BlockError::InvalidRange),
            _ => Err(BlockError::TransportFailed),
        }
    }

    fn cancel_read(
        &mut self,
        _session: SessionId,
        request: ReadRequestId,
    ) -> Result<bool, BlockError> {
        match self
            .0
            .rpc_call(
                OP_BRIDGE_RESOURCE_READ_CANCEL,
                request.0.to_le_bytes().to_vec(),
            )
            .map_err(|_| BlockError::TransportFailed)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 1 => match data[1] {
                0 => Ok(false),
                1 => Ok(true),
                _ => Err(BlockError::TransportFailed),
            },
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_block_error(data[1]).unwrap_or(BlockError::TransportFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(BlockError::Unavailable),
            AbiBridgeOutcome::Denied => Err(BlockError::WrongOwner),
            AbiBridgeOutcome::InvalidInput => Err(BlockError::InvalidRange),
            _ => Err(BlockError::TransportFailed),
        }
    }
}

pub(super) struct ChildAudioBridge<'a, R: Read, W: Write>(pub(super) &'a ChildIpcBus<'a, R, W>);

impl<R: Read, W: Write> AudioBridge for ChildAudioBridge<'_, R, W> {
    fn open_stream(
        &mut self,
        _session: SessionId,
        format: AudioFormat,
        ring_buffer_bytes: usize,
    ) -> Result<AudioStreamId, AudioError> {
        let ring = u32::try_from(ring_buffer_bytes).map_err(|_| AudioError::QuotaExceeded)?;
        let mut payload = Vec::with_capacity(10);
        payload.extend_from_slice(&format.sample_rate_hz.to_le_bytes());
        payload.push(format.channels);
        payload.push(format.sample_format.to_u32() as u8);
        payload.extend_from_slice(&ring.to_le_bytes());
        match self
            .0
            .rpc_call(OP_BRIDGE_AUDIO_OPEN, payload)
            .map_err(|_| AudioError::OutputFailed)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 5 && data[0] == 1 => {
                Ok(AudioStreamId(u32::from_le_bytes([
                    data[1], data[2], data[3], data[4],
                ])))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_audio_error(data[1]).unwrap_or(AudioError::OutputFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(AudioError::Unavailable),
            AbiBridgeOutcome::Denied => Err(AudioError::WrongOwner),
            AbiBridgeOutcome::InvalidInput => Err(AudioError::InvalidArgument),
            _ => Err(AudioError::OutputFailed),
        }
    }

    fn write_pcm(
        &mut self,
        _session: SessionId,
        stream: AudioStreamId,
        pcm_bytes: &[u8],
    ) -> Result<usize, AudioError> {
        let mut payload = Vec::with_capacity(4 + pcm_bytes.len());
        payload.extend_from_slice(&stream.0.to_le_bytes());
        payload.extend_from_slice(pcm_bytes);
        match self
            .0
            .rpc_call(OP_BRIDGE_AUDIO_WRITE, payload)
            .map_err(|_| AudioError::OutputFailed)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 5 && data[0] == 1 => {
                Ok(u32::from_le_bytes([data[1], data[2], data[3], data[4]]) as usize)
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_audio_error(data[1]).unwrap_or(AudioError::OutputFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(AudioError::Unavailable),
            AbiBridgeOutcome::Denied => Err(AudioError::WrongOwner),
            AbiBridgeOutcome::InvalidInput => Err(AudioError::InvalidArgument),
            _ => Err(AudioError::OutputFailed),
        }
    }

    fn clock_ms(&self, _session: SessionId, stream: AudioStreamId) -> Result<u64, AudioError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_AUDIO_CLOCK, stream.0.to_le_bytes().to_vec())
            .map_err(|_| AudioError::OutputFailed)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 9 && data[0] == 1 => {
                Ok(u64::from_le_bytes(
                    data[1..9]
                        .try_into()
                        .map_err(|_| AudioError::OutputFailed)?,
                ))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_audio_error(data[1]).unwrap_or(AudioError::OutputFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(AudioError::Unavailable),
            AbiBridgeOutcome::Denied => Err(AudioError::WrongOwner),
            AbiBridgeOutcome::InvalidInput => Err(AudioError::InvalidArgument),
            _ => Err(AudioError::OutputFailed),
        }
    }

    fn close_stream(
        &mut self,
        _session: SessionId,
        stream: AudioStreamId,
    ) -> Result<(), AudioError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_AUDIO_CLOSE, stream.0.to_le_bytes().to_vec())
            .map_err(|_| AudioError::OutputFailed)?
        {
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [1] => Ok(()),
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_audio_error(data[1]).unwrap_or(AudioError::OutputFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(AudioError::Unavailable),
            AbiBridgeOutcome::Denied => Err(AudioError::WrongOwner),
            AbiBridgeOutcome::InvalidInput => Err(AudioError::InvalidArgument),
            _ => Err(AudioError::OutputFailed),
        }
    }
}

pub(super) struct ChildFetchBridge<'a, R: Read, W: Write>(pub(super) &'a ChildIpcBus<'a, R, W>);

impl<R: Read, W: Write> FetchBridge for ChildFetchBridge<'_, R, W> {
    fn resolve_url(&self, _session: SessionId, raw: &str) -> Result<NetUrl, FetchError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_FETCH_RESOLVE_URL, raw.as_bytes().to_vec())
            .map_err(|_| FetchError::TransportFailed)?
        {
            AbiBridgeOutcome::Ok(data) if !data.is_empty() && data[0] == 1 => {
                let text =
                    std::str::from_utf8(&data[1..]).map_err(|_| FetchError::TransportFailed)?;
                NetUrl::parse_https_or_loopback_http(text).map_err(|_| FetchError::InvalidUrl)
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_fetch_error(data[1]).unwrap_or(FetchError::TransportFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(FetchError::Unavailable),
            AbiBridgeOutcome::Denied => Err(FetchError::UnauthorizedOrigin),
            AbiBridgeOutcome::InvalidInput => Err(FetchError::InvalidUrl),
            _ => Err(FetchError::TransportFailed),
        }
    }

    fn start_fetch(
        &mut self,
        _session: SessionId,
        req: FetchRequest,
    ) -> Result<FetchRequestId, FetchError> {
        let method_u8 = match req.method {
            FetchMethod::Get => 1u8,
            FetchMethod::Head => 2u8,
            FetchMethod::Post => 3u8,
            FetchMethod::Put => 4u8,
            FetchMethod::Delete => 5u8,
        };
        let url_str = format_net_url(&req.url);
        let url_bytes = url_str.as_bytes();
        let mut payload = Vec::with_capacity(5 + url_bytes.len() + req.body.len());
        payload.push(method_u8);
        let url_len = u32::try_from(url_bytes.len()).map_err(|_| FetchError::InvalidUrl)?;
        payload.extend_from_slice(&url_len.to_le_bytes());
        payload.extend_from_slice(url_bytes);
        payload.extend_from_slice(&req.body);
        match self
            .0
            .rpc_call(OP_BRIDGE_FETCH_START, payload)
            .map_err(|_| FetchError::TransportFailed)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 9 && data[0] == 1 => {
                let id = u64::from_le_bytes(
                    data[1..9]
                        .try_into()
                        .map_err(|_| FetchError::TransportFailed)?,
                );
                Ok(FetchRequestId(id))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_fetch_error(data[1]).unwrap_or(FetchError::TransportFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(FetchError::Unavailable),
            AbiBridgeOutcome::Denied => Err(FetchError::UnauthorizedOrigin),
            AbiBridgeOutcome::InvalidInput => Err(FetchError::InvalidUrl),
            _ => Err(FetchError::TransportFailed),
        }
    }

    fn poll_fetch(
        &mut self,
        _session: SessionId,
        request: FetchRequestId,
        max_len: usize,
    ) -> Result<FetchPoll, FetchError> {
        let cap = u32::try_from(max_len).unwrap_or(u32::MAX);
        let mut payload = Vec::with_capacity(12);
        payload.extend_from_slice(&request.0.to_le_bytes());
        payload.extend_from_slice(&cap.to_le_bytes());
        match self
            .0
            .rpc_call(OP_BRIDGE_FETCH_POLL, payload)
            .map_err(|_| FetchError::TransportFailed)?
        {
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [0] => Ok(FetchPoll::Pending),
            AbiBridgeOutcome::Ok(data) if data.len() >= 5 && data[0] == 1 => {
                let status = u16::from_le_bytes([data[1], data[2]]);
                let ct_len = u16::from_le_bytes([data[3], data[4]]) as usize;
                let ct_end = 5usize
                    .checked_add(ct_len)
                    .ok_or(FetchError::TransportFailed)?;
                if ct_end > data.len() {
                    return Err(FetchError::TransportFailed);
                }
                let content_type = if ct_len == 0 {
                    None
                } else {
                    Some(
                        std::str::from_utf8(&data[5..ct_end])
                            .map_err(|_| FetchError::TransportFailed)?
                            .to_owned(),
                    )
                };
                let body = data[ct_end..].to_vec();
                Ok(FetchPoll::Ready {
                    status,
                    content_type,
                    body,
                })
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 3 => Ok(FetchPoll::Failed(
                decode_fetch_error(data[1]).unwrap_or(FetchError::TransportFailed),
            )),
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_fetch_error(data[1]).unwrap_or(FetchError::TransportFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(FetchError::Unavailable),
            AbiBridgeOutcome::Denied => Err(FetchError::WrongOwner),
            AbiBridgeOutcome::InvalidInput => Err(FetchError::InvalidUrl),
            _ => Err(FetchError::TransportFailed),
        }
    }

    fn cancel_fetch(
        &mut self,
        _session: SessionId,
        request: FetchRequestId,
    ) -> Result<bool, FetchError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_FETCH_CANCEL, request.0.to_le_bytes().to_vec())
            .map_err(|_| FetchError::TransportFailed)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 1 => match data[1] {
                0 => Ok(false),
                1 => Ok(true),
                _ => Err(FetchError::TransportFailed),
            },
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_fetch_error(data[1]).unwrap_or(FetchError::TransportFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(FetchError::Unavailable),
            AbiBridgeOutcome::Denied => Err(FetchError::WrongOwner),
            AbiBridgeOutcome::InvalidInput => Err(FetchError::InvalidUrl),
            _ => Err(FetchError::TransportFailed),
        }
    }
}

pub(super) struct ChildWsBridge<'a, R: Read, W: Write>(pub(super) &'a ChildIpcBus<'a, R, W>);

impl<R: Read, W: Write> WsBridge for ChildWsBridge<'_, R, W> {
    fn resolve_url(&self, _session: SessionId, raw: &str) -> Result<WsUrl, WsError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_WS_RESOLVE_URL, raw.as_bytes().to_vec())
            .map_err(|_| WsError::TransportFailed)?
        {
            AbiBridgeOutcome::Ok(data) if !data.is_empty() && data[0] == 1 => {
                let text = std::str::from_utf8(&data[1..]).map_err(|_| WsError::TransportFailed)?;
                WsUrl::parse(text)
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_ws_error(data[1]).unwrap_or(WsError::TransportFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(WsError::Unavailable),
            AbiBridgeOutcome::Denied => Err(WsError::UnauthorizedOrigin),
            AbiBridgeOutcome::InvalidInput => Err(WsError::InvalidUrl),
            _ => Err(WsError::TransportFailed),
        }
    }

    fn open_ws(&mut self, _session: SessionId, url: WsUrl) -> Result<WsChannelId, WsError> {
        let url_str = format_ws_url(&url);
        match self
            .0
            .rpc_call(OP_BRIDGE_WS_OPEN, url_str.into_bytes())
            .map_err(|_| WsError::TransportFailed)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 9 && data[0] == 1 => {
                let id = u64::from_le_bytes(
                    data[1..9]
                        .try_into()
                        .map_err(|_| WsError::TransportFailed)?,
                );
                Ok(WsChannelId(id))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_ws_error(data[1]).unwrap_or(WsError::TransportFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(WsError::Unavailable),
            AbiBridgeOutcome::Denied => Err(WsError::UnauthorizedOrigin),
            AbiBridgeOutcome::InvalidInput => Err(WsError::InvalidUrl),
            _ => Err(WsError::TransportFailed),
        }
    }

    fn send_ws(
        &mut self,
        _session: SessionId,
        channel: WsChannelId,
        msg: WsMessage,
    ) -> Result<(), WsError> {
        let mut payload = Vec::with_capacity(9 + msg.payload.len());
        payload.extend_from_slice(&channel.0.to_le_bytes());
        payload.push(msg.kind.as_u8());
        payload.extend_from_slice(&msg.payload);
        match self
            .0
            .rpc_call(OP_BRIDGE_WS_SEND, payload)
            .map_err(|_| WsError::TransportFailed)?
        {
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [1] => Ok(()),
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_ws_error(data[1]).unwrap_or(WsError::TransportFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(WsError::Unavailable),
            AbiBridgeOutcome::Denied => Err(WsError::WrongOwner),
            AbiBridgeOutcome::InvalidInput => Err(WsError::InvalidMessage),
            _ => Err(WsError::TransportFailed),
        }
    }

    fn recv_ws(
        &mut self,
        _session: SessionId,
        channel: WsChannelId,
        max_len: usize,
    ) -> Result<WsPoll, WsError> {
        let cap = u32::try_from(max_len).unwrap_or(u32::MAX);
        let mut payload = Vec::with_capacity(12);
        payload.extend_from_slice(&channel.0.to_le_bytes());
        payload.extend_from_slice(&cap.to_le_bytes());
        match self
            .0
            .rpc_call(OP_BRIDGE_WS_RECV, payload)
            .map_err(|_| WsError::TransportFailed)?
        {
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [0] => Ok(WsPoll::Pending),
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [3] => Ok(WsPoll::Closed),
            AbiBridgeOutcome::Ok(data) if data.len() >= 2 && data[0] == 1 => {
                let kind = WsMessageKind::from_u8(data[1])?;
                let bytes = data[2..].to_vec();
                Ok(WsPoll::Message(WsMessage {
                    kind,
                    payload: bytes,
                }))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_ws_error(data[1]).unwrap_or(WsError::TransportFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(WsError::Unavailable),
            AbiBridgeOutcome::Denied => Err(WsError::WrongOwner),
            AbiBridgeOutcome::InvalidInput => Err(WsError::InvalidMessage),
            _ => Err(WsError::TransportFailed),
        }
    }

    fn close_ws(&mut self, _session: SessionId, channel: WsChannelId) -> Result<bool, WsError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_WS_CLOSE, channel.0.to_le_bytes().to_vec())
            .map_err(|_| WsError::TransportFailed)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 1 => match data[1] {
                0 => Ok(false),
                1 => Ok(true),
                _ => Err(WsError::TransportFailed),
            },
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_ws_error(data[1]).unwrap_or(WsError::TransportFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(WsError::Unavailable),
            AbiBridgeOutcome::Denied => Err(WsError::WrongOwner),
            AbiBridgeOutcome::InvalidInput => Err(WsError::InvalidMessage),
            _ => Err(WsError::TransportFailed),
        }
    }
}

pub(super) struct ChildClipboardBridge<'a, R: Read, W: Write>(pub(super) &'a ChildIpcBus<'a, R, W>);

impl<R: Read, W: Write> ClipboardBridge for ChildClipboardBridge<'_, R, W> {
    fn read_text(&self, _session: SessionId) -> Result<String, InputError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_CLIPBOARD_READ, vec![])
            .map_err(|_| InputError::Unavailable)?
        {
            AbiBridgeOutcome::Ok(data) if !data.is_empty() && data[0] == 1 => {
                String::from_utf8(data[1..].to_vec()).map_err(|_| InputError::InvalidEvent)
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_input_error(data[1]).unwrap_or(InputError::Unavailable))
            }
            AbiBridgeOutcome::Unavailable => Err(InputError::Unavailable),
            AbiBridgeOutcome::Denied => Err(InputError::NotFocused),
            AbiBridgeOutcome::InvalidInput => Err(InputError::InvalidEvent),
            _ => Err(InputError::Unavailable),
        }
    }

    fn write_text(&mut self, _session: SessionId, text: &str) -> Result<(), InputError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_CLIPBOARD_WRITE, text.as_bytes().to_vec())
            .map_err(|_| InputError::Unavailable)?
        {
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [1] => Ok(()),
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_input_error(data[1]).unwrap_or(InputError::Unavailable))
            }
            AbiBridgeOutcome::Unavailable => Err(InputError::Unavailable),
            AbiBridgeOutcome::Denied => Err(InputError::NotFocused),
            AbiBridgeOutcome::InvalidInput => Err(InputError::InvalidEvent),
            _ => Err(InputError::Unavailable),
        }
    }
}

pub(super) struct ChildLocalServerBridge<'a, R: Read, W: Write>(
    pub(super) &'a ChildIpcBus<'a, R, W>,
);

impl<R: Read, W: Write> wasos_protocol::LocalServerBridge for ChildLocalServerBridge<'_, R, W> {
    fn listen(
        &mut self,
        _session: SessionId,
        host: &str,
        port: u16,
    ) -> Result<wasos_protocol::LocalListenerId, wasos_protocol::LocalServerError> {
        use wasos_protocol::LocalServerError;
        let hbytes = host.as_bytes();
        let hlen = u16::try_from(hbytes.len()).map_err(|_| LocalServerError::ForbiddenBindHost)?;
        let mut payload = Vec::with_capacity(4 + hbytes.len());
        payload.extend_from_slice(&port.to_le_bytes());
        payload.extend_from_slice(&hlen.to_le_bytes());
        payload.extend_from_slice(hbytes);
        match self
            .0
            .rpc_call(OP_BRIDGE_LOCAL_LISTEN, payload)
            .map_err(|_| LocalServerError::IoFailed)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 9 && data[0] == 1 => {
                Ok(wasos_protocol::LocalListenerId(u64::from_le_bytes([
                    data[1], data[2], data[3], data[4], data[5], data[6], data[7], data[8],
                ])))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_local_server_error(data[1]).unwrap_or(LocalServerError::IoFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(LocalServerError::Unavailable),
            AbiBridgeOutcome::Denied => Err(LocalServerError::AirgapBlocked),
            AbiBridgeOutcome::InvalidInput => Err(LocalServerError::ForbiddenBindHost),
            _ => Err(LocalServerError::IoFailed),
        }
    }

    fn accept(
        &mut self,
        _session: SessionId,
        listener: wasos_protocol::LocalListenerId,
    ) -> Result<wasos_protocol::LocalServerAcceptPoll, wasos_protocol::LocalServerError> {
        use wasos_protocol::{LocalConnId, LocalServerAcceptPoll, LocalServerError};
        let payload = listener.0.to_le_bytes().to_vec();
        match self
            .0
            .rpc_call(OP_BRIDGE_LOCAL_ACCEPT, payload)
            .map_err(|_| LocalServerError::IoFailed)?
        {
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [0] => Ok(LocalServerAcceptPoll::None),
            AbiBridgeOutcome::Ok(data) if data.len() == 9 && data[0] == 1 => Ok(
                LocalServerAcceptPoll::Accepted(LocalConnId(u64::from_le_bytes([
                    data[1], data[2], data[3], data[4], data[5], data[6], data[7], data[8],
                ]))),
            ),
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_local_server_error(data[1]).unwrap_or(LocalServerError::IoFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(LocalServerError::Unavailable),
            AbiBridgeOutcome::Denied => Err(LocalServerError::AirgapBlocked),
            _ => Err(LocalServerError::IoFailed),
        }
    }

    fn recv(
        &mut self,
        _session: SessionId,
        conn: wasos_protocol::LocalConnId,
        max_len: usize,
    ) -> Result<wasos_protocol::LocalServerRecvPoll, wasos_protocol::LocalServerError> {
        use wasos_protocol::{LocalServerError, LocalServerRecvPoll};
        let max_u32 = u32::try_from(max_len).unwrap_or(u32::MAX);
        let mut payload = Vec::with_capacity(12);
        payload.extend_from_slice(&conn.0.to_le_bytes());
        payload.extend_from_slice(&max_u32.to_le_bytes());
        match self
            .0
            .rpc_call(OP_BRIDGE_LOCAL_RECV, payload)
            .map_err(|_| LocalServerError::IoFailed)?
        {
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [0] => Ok(LocalServerRecvPoll::Empty),
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [3] => Ok(LocalServerRecvPoll::Closed),
            AbiBridgeOutcome::Ok(data) if !data.is_empty() && data[0] == 1 => {
                Ok(LocalServerRecvPoll::Data(data[1..].to_vec()))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_local_server_error(data[1]).unwrap_or(LocalServerError::IoFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(LocalServerError::Unavailable),
            AbiBridgeOutcome::Denied => Err(LocalServerError::AirgapBlocked),
            _ => Err(LocalServerError::IoFailed),
        }
    }

    fn send(
        &mut self,
        _session: SessionId,
        conn: wasos_protocol::LocalConnId,
        data: &[u8],
    ) -> Result<usize, wasos_protocol::LocalServerError> {
        use wasos_protocol::LocalServerError;
        let len_u32 = u32::try_from(data.len()).map_err(|_| LocalServerError::ChunkTooLarge)?;
        let mut payload = Vec::with_capacity(12 + data.len());
        payload.extend_from_slice(&conn.0.to_le_bytes());
        payload.extend_from_slice(&len_u32.to_le_bytes());
        payload.extend_from_slice(data);
        match self
            .0
            .rpc_call(OP_BRIDGE_LOCAL_SEND, payload)
            .map_err(|_| LocalServerError::IoFailed)?
        {
            AbiBridgeOutcome::Ok(resp) if resp.len() == 5 && resp[0] == 1 => {
                Ok(u32::from_le_bytes([resp[1], resp[2], resp[3], resp[4]]) as usize)
            }
            AbiBridgeOutcome::Ok(resp) if resp.len() == 2 && resp[0] == 2 => {
                Err(decode_local_server_error(resp[1]).unwrap_or(LocalServerError::IoFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(LocalServerError::Unavailable),
            AbiBridgeOutcome::Denied => Err(LocalServerError::AirgapBlocked),
            _ => Err(LocalServerError::IoFailed),
        }
    }

    fn close_conn(
        &mut self,
        _session: SessionId,
        conn: wasos_protocol::LocalConnId,
    ) -> Result<bool, wasos_protocol::LocalServerError> {
        use wasos_protocol::LocalServerError;
        let payload = conn.0.to_le_bytes().to_vec();
        match self
            .0
            .rpc_call(OP_BRIDGE_LOCAL_CLOSE_CONN, payload)
            .map_err(|_| LocalServerError::IoFailed)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 1 => match data[1] {
                0 => Ok(false),
                1 => Ok(true),
                _ => Err(LocalServerError::IoFailed),
            },
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_local_server_error(data[1]).unwrap_or(LocalServerError::IoFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(LocalServerError::Unavailable),
            _ => Err(LocalServerError::IoFailed),
        }
    }

    fn close_listener(
        &mut self,
        _session: SessionId,
        listener: wasos_protocol::LocalListenerId,
    ) -> Result<bool, wasos_protocol::LocalServerError> {
        use wasos_protocol::LocalServerError;
        let payload = listener.0.to_le_bytes().to_vec();
        match self
            .0
            .rpc_call(OP_BRIDGE_LOCAL_CLOSE_LISTENER, payload)
            .map_err(|_| LocalServerError::IoFailed)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 1 => match data[1] {
                0 => Ok(false),
                1 => Ok(true),
                _ => Err(LocalServerError::IoFailed),
            },
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_local_server_error(data[1]).unwrap_or(LocalServerError::IoFailed))
            }
            AbiBridgeOutcome::Unavailable => Err(LocalServerError::Unavailable),
            _ => Err(LocalServerError::IoFailed),
        }
    }
}

pub(super) struct ChildStorageBridge<'a, R: Read, W: Write>(pub(super) &'a ChildIpcBus<'a, R, W>);

impl<R: Read, W: Write> StorageAbiBridge for ChildStorageBridge<'_, R, W> {
    fn get(&self, _session: SessionId, key: &str) -> Result<Option<Vec<u8>>, StorageError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_STORAGE_GET, key.as_bytes().to_vec())
            .map_err(|_| StorageError::IoError)?
        {
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [0] => Ok(None),
            AbiBridgeOutcome::Ok(data) if !data.is_empty() && data[0] == 1 => {
                Ok(Some(data[1..].to_vec()))
            }
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_storage_error(data[1]).unwrap_or(StorageError::IoError))
            }
            AbiBridgeOutcome::Unavailable => Err(StorageError::Unavailable),
            AbiBridgeOutcome::Denied => Err(StorageError::InvalidOrigin),
            AbiBridgeOutcome::InvalidInput => Err(StorageError::InvalidKey),
            _ => Err(StorageError::IoError),
        }
    }

    fn set(&mut self, _session: SessionId, key: &str, value: &[u8]) -> Result<(), StorageError> {
        let kbytes = key.as_bytes();
        let klen = u32::try_from(kbytes.len()).map_err(|_| StorageError::InvalidKey)?;
        let mut payload = Vec::with_capacity(4 + kbytes.len() + value.len());
        payload.extend_from_slice(&klen.to_le_bytes());
        payload.extend_from_slice(kbytes);
        payload.extend_from_slice(value);
        match self
            .0
            .rpc_call(OP_BRIDGE_STORAGE_SET, payload)
            .map_err(|_| StorageError::IoError)?
        {
            AbiBridgeOutcome::Ok(data) if data.as_slice() == [1] => Ok(()),
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_storage_error(data[1]).unwrap_or(StorageError::IoError))
            }
            AbiBridgeOutcome::Unavailable => Err(StorageError::Unavailable),
            AbiBridgeOutcome::Denied => Err(StorageError::InvalidOrigin),
            AbiBridgeOutcome::InvalidInput => Err(StorageError::InvalidKey),
            _ => Err(StorageError::IoError),
        }
    }

    fn delete(&mut self, _session: SessionId, key: &str) -> Result<bool, StorageError> {
        match self
            .0
            .rpc_call(OP_BRIDGE_STORAGE_DELETE, key.as_bytes().to_vec())
            .map_err(|_| StorageError::IoError)?
        {
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 1 => match data[1] {
                0 => Ok(false),
                1 => Ok(true),
                _ => Err(StorageError::IoError),
            },
            AbiBridgeOutcome::Ok(data) if data.len() == 2 && data[0] == 2 => {
                Err(decode_storage_error(data[1]).unwrap_or(StorageError::IoError))
            }
            AbiBridgeOutcome::Unavailable => Err(StorageError::Unavailable),
            AbiBridgeOutcome::Denied => Err(StorageError::InvalidOrigin),
            AbiBridgeOutcome::InvalidInput => Err(StorageError::InvalidKey),
            _ => Err(StorageError::IoError),
        }
    }
}
