use super::*;

impl ProcessBridgeDispatcher<'_, '_, '_, '_, '_, '_, '_, '_, '_, '_, '_> {
    pub(super) fn dispatch_fs(
        &mut self,
        owner: wasos_protocol::SessionId,
        op: u16,
        payload: &[u8],
    ) -> Option<wasos_worker::abi_ipc::AbiBridgeOutcome> {
        use wasos_protocol::{FileError, FileHandle, FilePickPoll, FileRights};
        use wasos_worker::abi_ipc::{
            AbiBridgeOutcome, MAX_ABI_BULK_PAYLOAD_BYTES, OP_BRIDGE_FS_DIR_LIST,
            OP_BRIDGE_FS_DIR_OPEN_FILE, OP_BRIDGE_FS_DIR_PICK_CANCEL, OP_BRIDGE_FS_DIR_PICK_POLL,
            OP_BRIDGE_FS_DIR_PICK_START, OP_BRIDGE_FS_DIR_REVOKE, OP_BRIDGE_FS_EXPORT,
            OP_BRIDGE_FS_PICK_CANCEL, OP_BRIDGE_FS_PICK_POLL, OP_BRIDGE_FS_PICK_START,
            OP_BRIDGE_FS_READ_RANGE, OP_BRIDGE_FS_REVOKE, OP_BRIDGE_FS_WRITE, encode_file_error,
        };
        Some(match op {
            OP_BRIDGE_FS_PICK_START => {
                if payload.len() != 1 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.fs.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let Some(rights) = FileRights::from_u32(payload[0] as u32) else {
                    return Some(AbiBridgeOutcome::InvalidInput);
                };
                match bridge.start_pick_file(owner, rights) {
                    Ok(FilePickPoll::Pending) => {
                        self.tracked.had_pending_pick = true;
                        AbiBridgeOutcome::Ok(vec![0])
                    }
                    Ok(FilePickPoll::Cancelled) => AbiBridgeOutcome::Ok(vec![3]),
                    Ok(FilePickPoll::Ready(handle)) => {
                        self.tracked.file_handles.push(handle);
                        let mut out = Vec::with_capacity(17);
                        out.push(1);
                        out.extend_from_slice(&handle.id.to_le_bytes());
                        out.extend_from_slice(&handle.generation.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_file_error(err)]),
                }
            }
            OP_BRIDGE_FS_PICK_POLL => {
                if !payload.is_empty() {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.fs.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                match bridge.poll_pick_file(owner) {
                    Ok(FilePickPoll::Pending) => AbiBridgeOutcome::Ok(vec![0]),
                    Ok(FilePickPoll::Cancelled) => {
                        self.tracked.had_pending_pick = false;
                        AbiBridgeOutcome::Ok(vec![3])
                    }
                    Ok(FilePickPoll::Ready(handle)) => {
                        self.tracked.had_pending_pick = false;
                        self.tracked.file_handles.push(handle);
                        let mut out = Vec::with_capacity(17);
                        out.push(1);
                        out.extend_from_slice(&handle.id.to_le_bytes());
                        out.extend_from_slice(&handle.generation.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => {
                        self.tracked.had_pending_pick = false;
                        AbiBridgeOutcome::Ok(vec![2, encode_file_error(err)])
                    }
                }
            }
            OP_BRIDGE_FS_PICK_CANCEL => {
                if !payload.is_empty() {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.fs.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                self.tracked.had_pending_pick = false;
                match bridge.cancel_pick_file(owner) {
                    Ok(cancelled) => AbiBridgeOutcome::Ok(vec![1, u8::from(cancelled)]),
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_file_error(err)]),
                }
            }
            OP_BRIDGE_FS_READ_RANGE => {
                if payload.len() != 28 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.fs.as_deref() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let handle = FileHandle {
                    id: u64::from_le_bytes(payload[0..8].try_into().unwrap()),
                    generation: u64::from_le_bytes(payload[8..16].try_into().unwrap()),
                };
                let offset = u64::from_le_bytes(payload[16..24].try_into().unwrap());
                let req_cap = u32::from_le_bytes(payload[24..28].try_into().unwrap()) as usize;
                let max_len = req_cap.min(MAX_ABI_BULK_PAYLOAD_BYTES.saturating_sub(2));
                match bridge.read_file_range(owner, handle, offset, max_len) {
                    Ok(bytes) => {
                        let mut out = Vec::with_capacity(1 + bytes.len());
                        out.push(1);
                        out.extend_from_slice(&bytes);
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => {
                        if err == FileError::Revoked {
                            self.tracked.file_handles.retain(|&h| h != handle);
                        }
                        AbiBridgeOutcome::Ok(vec![2, encode_file_error(err)])
                    }
                }
            }
            OP_BRIDGE_FS_WRITE => {
                if payload.len() < 16 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.fs.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let handle = FileHandle {
                    id: u64::from_le_bytes(payload[0..8].try_into().unwrap()),
                    generation: u64::from_le_bytes(payload[8..16].try_into().unwrap()),
                };
                match bridge.write_file(owner, handle, &payload[16..]) {
                    Ok(()) => AbiBridgeOutcome::Ok(vec![1]),
                    Err(err) => {
                        if err == FileError::Revoked {
                            self.tracked.file_handles.retain(|&h| h != handle);
                        }
                        AbiBridgeOutcome::Ok(vec![2, encode_file_error(err)])
                    }
                }
            }
            OP_BRIDGE_FS_EXPORT => {
                if payload.len() < 16 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.fs.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let handle = FileHandle {
                    id: u64::from_le_bytes(payload[0..8].try_into().unwrap()),
                    generation: u64::from_le_bytes(payload[8..16].try_into().unwrap()),
                };
                match bridge.export_file(owner, handle, &payload[16..]) {
                    Ok(()) => AbiBridgeOutcome::Ok(vec![1]),
                    Err(err) => {
                        if err == FileError::Revoked {
                            self.tracked.file_handles.retain(|&h| h != handle);
                        }
                        AbiBridgeOutcome::Ok(vec![2, encode_file_error(err)])
                    }
                }
            }
            OP_BRIDGE_FS_REVOKE => {
                if payload.len() != 16 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.fs.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let handle = FileHandle {
                    id: u64::from_le_bytes(payload[0..8].try_into().unwrap()),
                    generation: u64::from_le_bytes(payload[8..16].try_into().unwrap()),
                };
                self.tracked.file_handles.retain(|&h| h != handle);
                match bridge.revoke_file(owner, handle) {
                    Ok(()) => AbiBridgeOutcome::Ok(vec![1]),
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_file_error(err)]),
                }
            }
            OP_BRIDGE_FS_DIR_PICK_START => {
                if payload.len() != 1 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.fs.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let Some(rights) = FileRights::from_u32(payload[0] as u32) else {
                    return Some(AbiBridgeOutcome::InvalidInput);
                };
                match bridge.start_pick_dir(owner, rights) {
                    Ok(wasos_protocol::DirPickPoll::Pending) => {
                        self.tracked.had_pending_dir_pick = true;
                        AbiBridgeOutcome::Ok(vec![0])
                    }
                    Ok(wasos_protocol::DirPickPoll::Cancelled) => AbiBridgeOutcome::Ok(vec![3]),
                    Ok(wasos_protocol::DirPickPoll::Ready(handle)) => {
                        self.tracked.dir_handles.push(handle);
                        let mut out = Vec::with_capacity(17);
                        out.push(1);
                        out.extend_from_slice(&handle.id.to_le_bytes());
                        out.extend_from_slice(&handle.generation.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_file_error(err)]),
                }
            }
            OP_BRIDGE_FS_DIR_PICK_POLL => {
                if !payload.is_empty() {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.fs.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                match bridge.poll_pick_dir(owner) {
                    Ok(wasos_protocol::DirPickPoll::Pending) => AbiBridgeOutcome::Ok(vec![0]),
                    Ok(wasos_protocol::DirPickPoll::Cancelled) => {
                        self.tracked.had_pending_dir_pick = false;
                        AbiBridgeOutcome::Ok(vec![3])
                    }
                    Ok(wasos_protocol::DirPickPoll::Ready(handle)) => {
                        self.tracked.had_pending_dir_pick = false;
                        self.tracked.dir_handles.push(handle);
                        let mut out = Vec::with_capacity(17);
                        out.push(1);
                        out.extend_from_slice(&handle.id.to_le_bytes());
                        out.extend_from_slice(&handle.generation.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => {
                        self.tracked.had_pending_dir_pick = false;
                        AbiBridgeOutcome::Ok(vec![2, encode_file_error(err)])
                    }
                }
            }
            OP_BRIDGE_FS_DIR_PICK_CANCEL => {
                if !payload.is_empty() {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.fs.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                self.tracked.had_pending_dir_pick = false;
                match bridge.cancel_pick_dir(owner) {
                    Ok(cancelled) => AbiBridgeOutcome::Ok(vec![1, u8::from(cancelled)]),
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_file_error(err)]),
                }
            }
            OP_BRIDGE_FS_DIR_LIST => {
                if payload.len() < 16 || payload.len() > 16 + wasos_protocol::MAX_DIR_REL_PATH_BYTES
                {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.fs.as_deref() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let dir = wasos_protocol::DirHandle {
                    id: u64::from_le_bytes(payload[0..8].try_into().unwrap()),
                    generation: u64::from_le_bytes(payload[8..16].try_into().unwrap()),
                };
                let Ok(subpath) = std::str::from_utf8(&payload[16..]) else {
                    return Some(AbiBridgeOutcome::InvalidInput);
                };
                match bridge.list_dir(owner, dir, subpath) {
                    Ok(entries) => match wasos_protocol::encode_dir_entries(
                        &entries,
                        wasos_protocol::MAX_DIR_LIST_BYTES,
                    ) {
                        Ok(encoded) => {
                            let mut out = Vec::with_capacity(1 + encoded.len());
                            out.push(1);
                            out.extend_from_slice(&encoded);
                            AbiBridgeOutcome::Ok(out)
                        }
                        Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_file_error(err)]),
                    },
                    Err(err) => {
                        if err == FileError::Revoked {
                            self.tracked.dir_handles.retain(|&d| d != dir);
                        }
                        AbiBridgeOutcome::Ok(vec![2, encode_file_error(err)])
                    }
                }
            }
            OP_BRIDGE_FS_DIR_OPEN_FILE => {
                if payload.len() < 17 || payload.len() > 17 + wasos_protocol::MAX_DIR_REL_PATH_BYTES
                {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.fs.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let dir = wasos_protocol::DirHandle {
                    id: u64::from_le_bytes(payload[0..8].try_into().unwrap()),
                    generation: u64::from_le_bytes(payload[8..16].try_into().unwrap()),
                };
                let Some(rights) = FileRights::from_u32(payload[16] as u32) else {
                    return Some(AbiBridgeOutcome::InvalidInput);
                };
                let Ok(rel_path) = std::str::from_utf8(&payload[17..]) else {
                    return Some(AbiBridgeOutcome::InvalidInput);
                };
                match bridge.open_dir_file(owner, dir, rel_path, rights) {
                    Ok(handle) => {
                        self.tracked.file_handles.push(handle);
                        let mut out = Vec::with_capacity(17);
                        out.push(1);
                        out.extend_from_slice(&handle.id.to_le_bytes());
                        out.extend_from_slice(&handle.generation.to_le_bytes());
                        AbiBridgeOutcome::Ok(out)
                    }
                    Err(err) => {
                        if err == FileError::Revoked {
                            self.tracked.dir_handles.retain(|&d| d != dir);
                        }
                        AbiBridgeOutcome::Ok(vec![2, encode_file_error(err)])
                    }
                }
            }
            OP_BRIDGE_FS_DIR_REVOKE => {
                if payload.len() != 16 {
                    return Some(AbiBridgeOutcome::InvalidInput);
                }
                let Some(bridge) = self.fs.as_deref_mut() else {
                    return Some(AbiBridgeOutcome::Unavailable);
                };
                let dir = wasos_protocol::DirHandle {
                    id: u64::from_le_bytes(payload[0..8].try_into().unwrap()),
                    generation: u64::from_le_bytes(payload[8..16].try_into().unwrap()),
                };
                self.tracked.dir_handles.retain(|&d| d != dir);
                match bridge.revoke_dir(owner, dir) {
                    Ok(()) => AbiBridgeOutcome::Ok(vec![1]),
                    Err(err) => AbiBridgeOutcome::Ok(vec![2, encode_file_error(err)]),
                }
            }
            _ => return None,
        })
    }
}
