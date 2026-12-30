use super::*;

impl ProcessBridgeDispatcher<'_, '_, '_, '_, '_, '_, '_, '_, '_, '_, '_> {
    pub(super) fn dispatch_net(
        &mut self,
        owner: wasos_protocol::SessionId,
        op: u16,
        payload: &[u8],
    ) -> Option<wasos_worker::abi_ipc::AbiBridgeOutcome> {
        use wasos_protocol::{
            FetchError, FetchMethod, FetchPoll, FetchRequest, FetchRequestId, NetUrl, WsChannelId,
            WsError, WsMessage, WsMessageKind, WsPoll, WsUrl,
        };
        use wasos_worker::abi_ipc::{
            AbiBridgeOutcome, MAX_ABI_BULK_PAYLOAD_BYTES, OP_BRIDGE_FETCH_CANCEL,
            OP_BRIDGE_FETCH_POLL, OP_BRIDGE_FETCH_RESOLVE_URL, OP_BRIDGE_FETCH_START,
            OP_BRIDGE_LOCAL_ACCEPT, OP_BRIDGE_LOCAL_CLOSE_CONN, OP_BRIDGE_LOCAL_CLOSE_LISTENER,
            OP_BRIDGE_LOCAL_LISTEN, OP_BRIDGE_LOCAL_RECV, OP_BRIDGE_LOCAL_SEND, OP_BRIDGE_WS_CLOSE,
            OP_BRIDGE_WS_OPEN, OP_BRIDGE_WS_RECV, OP_BRIDGE_WS_RESOLVE_URL, OP_BRIDGE_WS_SEND,
            encode_fetch_error, encode_local_server_error, encode_ws_error,
        };
        Some(match op {
            OP_BRIDGE_FETCH_RESOLVE_URL => {
                let Ok(raw) = std::str::from_utf8(payload) else {
                    return Some(AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_fetch_error(FetchError::InvalidUrl),
                    ]));
                };
                let Some(bridge) = self.fetch.as_deref() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                match bridge.resolve_url(owner, raw) {
                    Ok(url) => {
                        let formatted = format_net_url(&url);
                        let mut out = Vec::with_capacity(1 + formatted.len());
                        out.push(1);
                        out.extend_from_slice(formatted.as_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_fetch_error(err)]),
                }
            }
            OP_BRIDGE_FETCH_START => {
                if payload.len() < 5 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.fetch.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let Some(method) = FetchMethod::from_u32(payload[0] as u32) else {
                    return Some(AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_fetch_error(FetchError::InvalidMethod),
                    ]));
                };
                let url_len =
                    u32::from_le_bytes([payload[1], payload[2], payload[3], payload[4]]) as usize;
                let Some(url_end) = 5usize.checked_add(url_len) else {
                    return Some(AbiBridgeOutcome::InvalidInput);
                };
                if url_end > payload.len() {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Ok(url_str) = std::str::from_utf8(&payload[5..url_end]) else {
                    return Some(AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_fetch_error(FetchError::InvalidUrl),
                    ]));
                };
                let Ok(url) = NetUrl::parse_https_or_loopback_http(url_str) else {
                    return Some(AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_fetch_error(FetchError::InvalidUrl),
                    ]));
                };
                let req = FetchRequest::new(url, method, Vec::new(), payload[url_end..].to_vec());
                match bridge.start_fetch(owner, req) {
                    Ok(req_id) => {
                        self.tracked.fetches.push(req_id);
                        let mut out = Vec::with_capacity(9);
                        out.push(1);
                        out.extend_from_slice(&req_id.0.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_fetch_error(err)]),
                }
            }
            OP_BRIDGE_FETCH_POLL => {
                if payload.len() != 12 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.fetch.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let req_id = FetchRequestId(u64::from_le_bytes(payload[0..8].try_into().unwrap()));
                let req_cap = u32::from_le_bytes(payload[8..12].try_into().unwrap()) as usize;
                let max_len = req_cap.min(MAX_ABI_BULK_PAYLOAD_BYTES.saturating_sub(1024));
                match bridge.poll_fetch(owner, req_id, max_len) {
                    Ok(FetchPoll::Pending) => AbiBridgeOutcome::Ok(vec![0]),
                    Ok(FetchPoll::Ready {
                        status,
                        content_type,
                        body,
                    }) => {
                        self.tracked.fetches.retain(|&r| r != req_id);
                        let ct_bytes = content_type.as_deref().map_or(&[][..], str::as_bytes);
                        let Ok(ct_len) = u16::try_from(ct_bytes.len()) else {
                            return Some(AbiBridgeOutcome::Ok(vec![
                                2,
                                encode_fetch_error(FetchError::InvalidResponseMeta),
                            ]));
                        };
                        let mut out = Vec::with_capacity(5 + ct_bytes.len() + body.len());
                        out.push(1);
                        out.extend_from_slice(&status.to_le_bytes());
                        out.extend_from_slice(&ct_len.to_le_bytes());
                        out.extend_from_slice(ct_bytes);
                        out.extend_from_slice(&body);
                        AbiBridgeOutcome::Ok(out)
                    }
                    Ok(FetchPoll::Failed(err)) => {
                        self.tracked.fetches.retain(|&r| r != req_id);
                        AbiBridgeOutcome::Ok(vec![3, encode_fetch_error(err)])
                    }
                    Err(err) => {
                        if err != FetchError::WrongOwner {
                            self.tracked.fetches.retain(|&r| r != req_id);
                        }
                        AbiBridgeOutcome::Ok(vec![2, encode_fetch_error(err)])
                    }
                }
            }
            OP_BRIDGE_FETCH_CANCEL => {
                if payload.len() != 8 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.fetch.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let req_id = FetchRequestId(u64::from_le_bytes(payload[0..8].try_into().unwrap()));
                match bridge.cancel_fetch(owner, req_id) {
                    Ok(cancelled) => {
                        self.tracked.fetches.retain(|&r| r != req_id);
                        AbiBridgeOutcome::Ok(vec![1, u8::from(cancelled)])
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_fetch_error(err)]),
                }
            }
            OP_BRIDGE_WS_RESOLVE_URL => {
                let Ok(raw) = std::str::from_utf8(payload) else {
                    return Some(AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_ws_error(WsError::InvalidUrl),
                    ]));
                };
                let Some(bridge) = self.ws.as_deref() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                match bridge.resolve_url(owner, raw) {
                    Ok(url) => {
                        let formatted = format_ws_url(&url);
                        let mut out = Vec::with_capacity(1 + formatted.len());
                        out.push(1);
                        out.extend_from_slice(formatted.as_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_ws_error(err)]),
                }
            }
            OP_BRIDGE_WS_OPEN => {
                let Ok(raw) = std::str::from_utf8(payload) else {
                    return Some(AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_ws_error(WsError::InvalidUrl),
                    ]));
                };
                let Some(bridge) = self.ws.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let Ok(url) = WsUrl::parse(raw) else {
                    return Some(AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_ws_error(WsError::InvalidUrl),
                    ]));
                };
                match bridge.open_ws(owner, url) {
                    Ok(ch_id) => {
                        self.tracked.ws_channels.push(ch_id);
                        let mut out = Vec::with_capacity(9);
                        out.push(1);
                        out.extend_from_slice(&ch_id.0.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_ws_error(err)]),
                }
            }
            OP_BRIDGE_WS_SEND => {
                if payload.len() < 9 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.ws.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let ch_id = WsChannelId(u64::from_le_bytes(payload[0..8].try_into().unwrap()));
                let Ok(kind) = WsMessageKind::from_u8(payload[8]) else {
                    return Some(AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_ws_error(WsError::InvalidMessage),
                    ]));
                };
                let msg = WsMessage {
                    kind,
                    payload: payload[9..].to_vec(),
                };
                match bridge.send_ws(owner, ch_id, msg) {
                    Ok(()) => AbiBridgeOutcome::Ok(vec![1]),
                    Err(err) => {
                        if matches!(
                            err,
                            WsError::Closed | WsError::StaleGeneration | WsError::Cancelled
                        ) {
                            self.tracked.ws_channels.retain(|&c| c != ch_id);
                        }
                        AbiBridgeOutcome::Ok(vec![2, encode_ws_error(err)])
                    }
                }
            }
            OP_BRIDGE_WS_RECV => {
                if payload.len() != 12 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.ws.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let ch_id = WsChannelId(u64::from_le_bytes(payload[0..8].try_into().unwrap()));
                let req_cap = u32::from_le_bytes(payload[8..12].try_into().unwrap()) as usize;
                let max_len = req_cap.min(MAX_ABI_BULK_PAYLOAD_BYTES.saturating_sub(4));
                match bridge.recv_ws(owner, ch_id, max_len) {
                    Ok(WsPoll::Pending) => AbiBridgeOutcome::Ok(vec![0]),
                    Ok(WsPoll::Closed) => {
                        self.tracked.ws_channels.retain(|&c| c != ch_id);
                        AbiBridgeOutcome::Ok(vec![3])
                    }
                    Ok(WsPoll::Message(msg)) => {
                        let mut out = Vec::with_capacity(2 + msg.payload.len());
                        out.push(1);
                        out.push(msg.kind.as_u8());
                        out.extend_from_slice(&msg.payload);
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => {
                        if matches!(
                            err,
                            WsError::Closed
                                | WsError::StaleGeneration
                                | WsError::Cancelled
                                | WsError::InvalidFrame
                                | WsError::InvalidMessage
                                | WsError::TransportFailed
                                | WsError::HandshakeFailed
                        ) {
                            self.tracked.ws_channels.retain(|&c| c != ch_id);
                        }
                        AbiBridgeOutcome::Ok(vec![2, encode_ws_error(err)])
                    }
                }
            }
            OP_BRIDGE_WS_CLOSE => {
                if payload.len() != 8 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.ws.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let ch_id = WsChannelId(u64::from_le_bytes(payload[0..8].try_into().unwrap()));
                match bridge.close_ws(owner, ch_id) {
                    Ok(closed) => {
                        self.tracked.ws_channels.retain(|&c| c != ch_id);
                        AbiBridgeOutcome::Ok(vec![1, u8::from(closed)])
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_ws_error(err)]),
                }
            }
            OP_BRIDGE_LOCAL_LISTEN => {
                if payload.len() < 4 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.local_server.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let port = u16::from_le_bytes([payload[0], payload[1]]);
                let hlen = u16::from_le_bytes([payload[2], payload[3]]) as usize;
                let Some(hend) = 4usize.checked_add(hlen) else {
                    return Some(AbiBridgeOutcome::InvalidInput);
                };
                if hend != payload.len() {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Ok(host) = std::str::from_utf8(&payload[4..hend]) else {
                    return Some(AbiBridgeOutcome::Ok(vec![
                        2,
                        encode_local_server_error(
                            wasos_protocol::LocalServerError::ForbiddenBindHost,
                        ),
                    ]));
                };
                match bridge.listen(owner, host, port) {
                    Ok(listener_id) => {
                        self.tracked.local_listeners.push(listener_id);
                        let mut out = Vec::with_capacity(9);
                        out.push(1);
                        out.extend_from_slice(&listener_id.0.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_local_server_error(err)]),
                }
            }
            OP_BRIDGE_LOCAL_ACCEPT => {
                if payload.len() != 8 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.local_server.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let listener_id = wasos_protocol::LocalListenerId(u64::from_le_bytes([
                    payload[0], payload[1], payload[2], payload[3], payload[4], payload[5],
                    payload[6], payload[7],
                ]));
                match bridge.accept(owner, listener_id) {
                    Ok(wasos_protocol::LocalServerAcceptPoll::None) => {
                        AbiBridgeOutcome::Ok(vec![0])
                    }
                    Ok(wasos_protocol::LocalServerAcceptPoll::Accepted(conn_id)) => {
                        self.tracked.local_conns.push(conn_id);
                        let mut out = Vec::with_capacity(9);
                        out.push(1);
                        out.extend_from_slice(&conn_id.0.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_local_server_error(err)]),
                }
            }
            OP_BRIDGE_LOCAL_RECV => {
                if payload.len() != 12 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.local_server.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let conn_id = wasos_protocol::LocalConnId(u64::from_le_bytes([
                    payload[0], payload[1], payload[2], payload[3], payload[4], payload[5],
                    payload[6], payload[7],
                ]));
                let max_len =
                    u32::from_le_bytes([payload[8], payload[9], payload[10], payload[11]]) as usize;
                match bridge.recv(owner, conn_id, max_len) {
                    Ok(wasos_protocol::LocalServerRecvPoll::Empty) => AbiBridgeOutcome::Ok(vec![0]),
                    Ok(wasos_protocol::LocalServerRecvPoll::Closed) => {
                        self.tracked.local_conns.retain(|&c| c != conn_id);
                        AbiBridgeOutcome::Ok(vec![3])
                    }
                    Ok(wasos_protocol::LocalServerRecvPoll::Data(bytes)) => {
                        let mut out = Vec::with_capacity(1 + bytes.len());
                        out.push(1);
                        out.extend_from_slice(&bytes);
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => {
                        if matches!(
                            err,
                            wasos_protocol::LocalServerError::Closed
                                | wasos_protocol::LocalServerError::StaleGeneration
                                | wasos_protocol::LocalServerError::AirgapBlocked
                                | wasos_protocol::LocalServerError::NotFound
                        ) {
                            self.tracked.local_conns.retain(|&c| c != conn_id);
                        }
                        AbiBridgeOutcome::Ok(vec![2, encode_local_server_error(err)])
                    }
                }
            }
            OP_BRIDGE_LOCAL_SEND => {
                if payload.len() < 12 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.local_server.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let conn_id = wasos_protocol::LocalConnId(u64::from_le_bytes([
                    payload[0], payload[1], payload[2], payload[3], payload[4], payload[5],
                    payload[6], payload[7],
                ]));
                let data_len =
                    u32::from_le_bytes([payload[8], payload[9], payload[10], payload[11]]) as usize;
                let Some(dend) = 12usize.checked_add(data_len) else {
                    return Some(AbiBridgeOutcome::InvalidInput);
                };
                if dend != payload.len() {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                match bridge.send(owner, conn_id, &payload[12..dend]) {
                    Ok(sent) => {
                        let mut out = Vec::with_capacity(5);
                        out.push(1);
                        out.extend_from_slice(&(sent as u32).to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => {
                        if matches!(
                            err,
                            wasos_protocol::LocalServerError::Closed
                                | wasos_protocol::LocalServerError::StaleGeneration
                                | wasos_protocol::LocalServerError::AirgapBlocked
                                | wasos_protocol::LocalServerError::NotFound
                        ) {
                            self.tracked.local_conns.retain(|&c| c != conn_id);
                        }
                        AbiBridgeOutcome::Ok(vec![2, encode_local_server_error(err)])
                    }
                }
            }
            OP_BRIDGE_LOCAL_CLOSE_CONN => {
                if payload.len() != 8 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.local_server.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let conn_id = wasos_protocol::LocalConnId(u64::from_le_bytes([
                    payload[0], payload[1], payload[2], payload[3], payload[4], payload[5],
                    payload[6], payload[7],
                ]));
                match bridge.close_conn(owner, conn_id) {
                    Ok(closed) => {
                        self.tracked.local_conns.retain(|&c| c != conn_id);
                        AbiBridgeOutcome::Ok(vec![1, u8::from(closed)])
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_local_server_error(err)]),
                }
            }
            OP_BRIDGE_LOCAL_CLOSE_LISTENER => {
                if payload.len() != 8 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.local_server.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let listener_id = wasos_protocol::LocalListenerId(u64::from_le_bytes([
                    payload[0], payload[1], payload[2], payload[3], payload[4], payload[5],
                    payload[6], payload[7],
                ]));
                match bridge.close_listener(owner, listener_id) {
                    Ok(closed) => {
                        self.tracked.local_listeners.retain(|&l| l != listener_id);
                        AbiBridgeOutcome::Ok(vec![1, u8::from(closed)])
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_local_server_error(err)]),
                }
            }
            _ => return None,
        })
    }
}
