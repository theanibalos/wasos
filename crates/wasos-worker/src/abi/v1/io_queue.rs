//! Motor de colas asíncronas `io_submit` / `io_poll` / `io_cancel` de `wasos_v1`.

use super::super::{AbiHostState, guest_memory_len, guest_read_vec, guest_write_slice};
use super::{
    map_audio_err, map_block_err, map_fetch_err, map_file_err, map_gpu_err, map_gpu_upload_err,
    map_input_err, map_local_server_err, map_media_err, map_storage_err, map_ws_err,
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use wasmtime::{Caller, Linker};
use wasos_abi::{
    ABI_V1_MODULE, AbiStatus, CQ_ENTRY_BYTES, CqEntry, IoOp, MAX_IO_IN_FLIGHT, SQ_ENTRY_BYTES,
    SqEntry, validate_batch_count,
};
use wasos_protocol::{
    AbiError, AudioFormat, AudioSampleFormat, ByteRange, DirPickPoll, FETCH_MAX_BODY_BYTES,
    FetchMethod, FetchPoll, FetchRequest, FetchRequestId, FilePickPoll, FileRights,
    GpuCompletionStatus, GpuReadId, GpuReadStatus, GpuTextureRegion, GpuTicket,
    LocalServerAcceptPoll, LocalServerRecvPoll, MAX_CLIPBOARD_BYTES, ReadPoll, ReadRequestId,
    ResourceId, WsMessage, WsMessageKind, WsPoll, encode_dir_entries, validate_clipboard_text,
};

#[derive(Debug, Clone, Copy)]
enum PendingKind {
    FsPickFile(FileRights),
    FsPickDir(FileRights),
    ResourceRead {
        req_id: ReadRequestId,
        out_ptr: u32,
        out_cap: u32,
    },
    Fetch {
        req_id: FetchRequestId,
        out_ptr: u32,
        out_cap: u32,
    },
    GpuRead {
        read_id: GpuReadId,
        out_ptr: u32,
        out_cap: u32,
    },
    GpuWaitTicket {
        ticket: GpuTicket,
    },
}

#[derive(Debug, Clone, Copy)]
struct InFlightOp {
    generation: u64,
    kind: PendingKind,
}

/// Motor acotado SQ/CQ por instancia `wasos_v1`.
#[derive(Debug)]
pub(crate) struct IoQueueEngine {
    generation: u64,
    in_flight: BTreeMap<u64, InFlightOp>,
    completions: VecDeque<CqEntry>,
}

impl Default for IoQueueEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl IoQueueEngine {
    pub(crate) const fn new() -> Self {
        Self {
            generation: 1,
            in_flight: BTreeMap::new(),
            completions: VecDeque::new(),
        }
    }

    pub(crate) fn in_flight_len(&self) -> usize {
        self.in_flight.len()
    }

    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    /// Incrementa la generación (p. ej. navegación o cierre): las operaciones
    /// pendientes emitirán `StaleGeneration` y sus resultados se descartarán.
    #[allow(dead_code)]
    pub(crate) fn bump_generation(&mut self) {
        self.generation = self.generation.saturating_add(1);
    }

    fn complete(&mut self, req_id: u64, status: AbiStatus, value: i64, aux: u64) {
        self.completions.push_back(CqEntry {
            req_id,
            status: status.as_i32(),
            flags: 0,
            value,
            aux,
        });
    }

    /// Cancela todas las operaciones pendientes (cierre/drop/error de init).
    pub(crate) fn cancel_all(&mut self, st: &mut AbiHostState) {
        let ops = std::mem::take(&mut self.in_flight);
        for (_, op) in ops {
            cancel_kind(st, op.kind);
        }
        self.completions.clear();
    }
}

fn read_u32_le(bytes: &[u8], off: usize) -> Option<u32> {
    let slice = bytes.get(off..off + 4)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn cancel_kind(st: &mut AbiHostState, kind: PendingKind) {
    let session = st.session;
    match kind {
        PendingKind::FsPickFile(_) => {
            if let Some(bridge_ptr) = st.fs_bridge {
                // SAFETY: `HostBridgeScope` mantiene válido `fs_bridge`.
                let _ = unsafe { (&mut *bridge_ptr).cancel_pick_file(session) };
            }
        }
        PendingKind::FsPickDir(_) => {
            if let Some(bridge_ptr) = st.fs_bridge {
                // SAFETY: `HostBridgeScope` mantiene válido `fs_bridge`.
                let _ = unsafe { (&mut *bridge_ptr).cancel_pick_dir(session) };
            }
        }
        PendingKind::ResourceRead { req_id, .. } => {
            if let Some(bridge_ptr) = st.resource_bridge {
                // SAFETY: `HostBridgeScope` mantiene válido `resource_bridge`.
                let _ = unsafe { (&mut *bridge_ptr).cancel_read(session, req_id) };
            }
        }
        PendingKind::Fetch { req_id, .. } => {
            if let Some(bridge_ptr) = st.fetch_bridge {
                // SAFETY: `HostBridgeScope` mantiene válido `fetch_bridge`.
                let _ = unsafe { (&mut *bridge_ptr).cancel_fetch(session, req_id) };
            }
        }
        PendingKind::GpuRead { read_id, .. } => {
            if let Some(bridge_ptr) = st.gpu_bridge {
                // SAFETY: `HostBridgeScope` mantiene válido `gpu_bridge`.
                let _ = unsafe { (&mut *bridge_ptr).read_buffer_cancel(session, read_id) };
            }
        }
        PendingKind::GpuWaitTicket { .. } => {}
    }
}

fn cancel_single(st: &mut AbiHostState, req_id: u64, emit_cq: bool) -> AbiStatus {
    let Some(op) = st.v1_io.in_flight.remove(&req_id) else {
        return AbiStatus::NotFound;
    };
    cancel_kind(st, op.kind);
    if emit_cq {
        st.v1_io.complete(req_id, AbiStatus::Canceled, 0, 0);
    }
    AbiStatus::Ok
}

fn dispatch_entry(caller: &mut Caller<'_, AbiHostState>, entry: SqEntry) {
    let Some(op) = IoOp::from_u16(entry.op) else {
        caller
            .data_mut()
            .v1_io
            .complete(entry.req_id, AbiStatus::Unsupported, 0, 0);
        return;
    };
    let session = caller.data().session;
    let generation = caller.data().v1_io.generation();

    match op {
        IoOp::FsPickFile => {
            if !caller.data().user_activated {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::PermissionDenied, 0, 0);
                return;
            }
            let Ok(rights_u32) = u32::try_from(entry.arg0) else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::InvalidArg, 0, 0);
                return;
            };
            let Some(rights) = FileRights::from_u32(rights_u32) else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::InvalidArg, 0, 0);
                return;
            };
            let Some(bridge_ptr) = caller.data().fs_bridge else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::Unavailable, 0, 0);
                return;
            };
            {
                let st = caller.data_mut();
                st.user_activated = false;
                st.activation_used_in_frame = true;
            }
            // SAFETY: `HostBridgeScope` mantiene válido `fs_bridge`.
            match unsafe { (&mut *bridge_ptr).start_pick_file(session, rights) } {
                Ok(FilePickPoll::Pending) => {
                    caller.data_mut().v1_io.in_flight.insert(
                        entry.req_id,
                        InFlightOp {
                            generation,
                            kind: PendingKind::FsPickFile(rights),
                        },
                    );
                }
                Ok(FilePickPoll::Cancelled) => {
                    caller
                        .data_mut()
                        .v1_io
                        .complete(entry.req_id, AbiStatus::Canceled, 0, 0);
                }
                Ok(FilePickPoll::Ready(fh)) => {
                    let st = caller.data_mut();
                    match st.v1_handles.insert_file(fh, rights) {
                        Ok(id) => st.v1_io.complete(entry.req_id, AbiStatus::Ok, id, 0),
                        Err(status) => {
                            let _ = unsafe { (&mut *bridge_ptr).revoke_file(session, fh) };
                            st.v1_io.complete(entry.req_id, status, 0, 0);
                        }
                    }
                }
                Err(e) => caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, map_file_err(e), 0, 0),
            }
        }
        IoOp::FsPickDir => {
            if !caller.data().user_activated {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::PermissionDenied, 0, 0);
                return;
            }
            let Ok(rights_u32) = u32::try_from(entry.arg0) else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::InvalidArg, 0, 0);
                return;
            };
            let Some(rights) = FileRights::from_u32(rights_u32) else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::InvalidArg, 0, 0);
                return;
            };
            let Some(bridge_ptr) = caller.data().fs_bridge else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::Unavailable, 0, 0);
                return;
            };
            // SAFETY: `HostBridgeScope` mantiene válido `fs_bridge`.
            match unsafe { (&mut *bridge_ptr).start_pick_dir(session, rights) } {
                Ok(DirPickPoll::Pending) => {
                    let st = caller.data_mut();
                    st.user_activated = false;
                    st.activation_used_in_frame = true;
                    st.v1_io.in_flight.insert(
                        entry.req_id,
                        InFlightOp {
                            generation,
                            kind: PendingKind::FsPickDir(rights),
                        },
                    );
                }
                Ok(DirPickPoll::Cancelled) => {
                    let st = caller.data_mut();
                    st.user_activated = false;
                    st.activation_used_in_frame = true;
                    st.v1_io.complete(entry.req_id, AbiStatus::Canceled, 0, 0);
                }
                Ok(DirPickPoll::Ready(dh)) => {
                    let st = caller.data_mut();
                    st.user_activated = false;
                    st.activation_used_in_frame = true;
                    match st.v1_handles.insert_dir(dh, rights) {
                        Ok(id) => st.v1_io.complete(entry.req_id, AbiStatus::Ok, id, 0),
                        Err(status) => {
                            let _ = unsafe { (&mut *bridge_ptr).revoke_dir(session, dh) };
                            st.v1_io.complete(entry.req_id, status, 0, 0);
                        }
                    }
                }
                Err(e) => caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, map_file_err(e), 0, 0),
            }
        }
        IoOp::FsRead => {
            let Some((fh, rights)) = caller.data().v1_handles.get_file(entry.handle) else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::InvalidArg, 0, 0);
                return;
            };
            if !rights.can_read() || entry.offset < 0 {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::PermissionDenied, 0, 0);
                return;
            }
            let Some(bridge_ptr) = caller.data().fs_bridge else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::Unavailable, 0, 0);
                return;
            };
            let res = if entry.offset == 0 && entry.flags & 1 != 0 {
                // SAFETY: `HostBridgeScope` mantiene válido `fs_bridge`.
                unsafe { (&*bridge_ptr).read_file(session, fh) }
            } else {
                // SAFETY: `HostBridgeScope` mantiene válido `fs_bridge`.
                unsafe {
                    (&*bridge_ptr).read_file_range(
                        session,
                        fh,
                        entry.offset as u64,
                        entry.out_cap as usize,
                    )
                }
            };
            match res {
                Ok(bytes) => {
                    if bytes.len() > entry.out_cap as usize {
                        caller.data_mut().v1_io.complete(
                            entry.req_id,
                            AbiStatus::QuotaExceeded,
                            bytes.len() as i64,
                            0,
                        );
                        return;
                    }
                    if !guest_write_slice(caller, entry.out_ptr as i32, &bytes) {
                        caller.data_mut().v1_io.complete(
                            entry.req_id,
                            AbiStatus::MemoryFault,
                            0,
                            0,
                        );
                        return;
                    }
                    caller.data_mut().v1_io.complete(
                        entry.req_id,
                        AbiStatus::Ok,
                        bytes.len() as i64,
                        0,
                    );
                }
                Err(e) => caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, map_file_err(e), 0, 0),
            }
        }
        IoOp::FsWrite => {
            let Some((fh, rights)) = caller.data().v1_handles.get_file(entry.handle) else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::InvalidArg, 0, 0);
                return;
            };
            let is_export = entry.flags & 1 != 0;
            if (!is_export && !rights.can_write()) || (is_export && !rights.can_export()) {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::PermissionDenied, 0, 0);
                return;
            }
            let Some(data) = guest_read_vec(caller, entry.ptr as i32, entry.len as usize) else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::MemoryFault, 0, 0);
                return;
            };
            let Some(bridge_ptr) = caller.data().fs_bridge else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::Unavailable, 0, 0);
                return;
            };
            // SAFETY: `HostBridgeScope` mantiene válido `fs_bridge`.
            let res = if is_export {
                unsafe { (&mut *bridge_ptr).export_file(session, fh, &data) }
            } else {
                unsafe { (&mut *bridge_ptr).write_file(session, fh, &data) }
            };
            match res {
                Ok(()) => caller.data_mut().v1_io.complete(
                    entry.req_id,
                    AbiStatus::Ok,
                    data.len() as i64,
                    0,
                ),
                Err(e) => caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, map_file_err(e), 0, 0),
            }
        }
        IoOp::FsDirList => {
            let Some((dh, _)) = caller.data().v1_handles.get_dir(entry.handle) else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::InvalidArg, 0, 0);
                return;
            };
            let Some(sub_bytes) = guest_read_vec(caller, entry.ptr as i32, entry.len as usize)
            else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::MemoryFault, 0, 0);
                return;
            };
            let Ok(subpath) = std::str::from_utf8(&sub_bytes) else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::InvalidArg, 0, 0);
                return;
            };
            let Some(bridge_ptr) = caller.data().fs_bridge else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::Unavailable, 0, 0);
                return;
            };
            // SAFETY: `HostBridgeScope` mantiene válido `fs_bridge`.
            match unsafe { (&*bridge_ptr).list_dir(session, dh, subpath) } {
                Ok(entries) => match encode_dir_entries(&entries, entry.out_cap as usize) {
                    Ok(encoded) => {
                        if !guest_write_slice(caller, entry.out_ptr as i32, &encoded) {
                            caller.data_mut().v1_io.complete(
                                entry.req_id,
                                AbiStatus::MemoryFault,
                                0,
                                0,
                            );
                        } else {
                            caller.data_mut().v1_io.complete(
                                entry.req_id,
                                AbiStatus::Ok,
                                encoded.len() as i64,
                                entries.len() as u64,
                            );
                        }
                    }
                    Err(e) => caller
                        .data_mut()
                        .v1_io
                        .complete(entry.req_id, map_file_err(e), 0, 0),
                },
                Err(e) => caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, map_file_err(e), 0, 0),
            }
        }
        IoOp::FsDirOpenFile => {
            let Some((dh, _)) = caller.data().v1_handles.get_dir(entry.handle) else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::InvalidArg, 0, 0);
                return;
            };
            let Ok(rights_u32) = u32::try_from(entry.arg0) else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::InvalidArg, 0, 0);
                return;
            };
            let Some(rights) = FileRights::from_u32(rights_u32) else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::InvalidArg, 0, 0);
                return;
            };
            let Some(path_bytes) = guest_read_vec(caller, entry.ptr as i32, entry.len as usize)
            else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::MemoryFault, 0, 0);
                return;
            };
            let Ok(rel_path) = std::str::from_utf8(&path_bytes) else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::InvalidArg, 0, 0);
                return;
            };
            let Some(bridge_ptr) = caller.data().fs_bridge else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::Unavailable, 0, 0);
                return;
            };
            // SAFETY: `HostBridgeScope` mantiene válido `fs_bridge`.
            match unsafe { (&mut *bridge_ptr).open_dir_file(session, dh, rel_path, rights) } {
                Ok(fh) => {
                    let st = caller.data_mut();
                    match st.v1_handles.insert_file(fh, rights) {
                        Ok(id) => st.v1_io.complete(entry.req_id, AbiStatus::Ok, id, 0),
                        Err(status) => {
                            let _ = unsafe { (&mut *bridge_ptr).revoke_file(session, fh) };
                            st.v1_io.complete(entry.req_id, status, 0, 0);
                        }
                    }
                }
                Err(e) => caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, map_file_err(e), 0, 0),
            }
        }
        IoOp::ResourceInfo => {
            let Some(bridge_ptr) = caller.data().resource_bridge else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::Unavailable, 0, 0);
                return;
            };
            // SAFETY: `HostBridgeScope` mantiene válido `resource_bridge`.
            match unsafe { (&*bridge_ptr).resource_info(session, entry.arg0 as usize) } {
                Ok(Some(info)) => {
                    let encoded = info.encode();
                    if (entry.out_cap as usize) < encoded.len() {
                        caller.data_mut().v1_io.complete(
                            entry.req_id,
                            AbiStatus::QuotaExceeded,
                            encoded.len() as i64,
                            0,
                        );
                    } else if !guest_write_slice(caller, entry.out_ptr as i32, &encoded) {
                        caller.data_mut().v1_io.complete(
                            entry.req_id,
                            AbiStatus::MemoryFault,
                            0,
                            0,
                        );
                    } else {
                        caller.data_mut().v1_io.complete(
                            entry.req_id,
                            AbiStatus::Ok,
                            1,
                            encoded.len() as u64,
                        );
                    }
                }
                Ok(None) => {
                    caller
                        .data_mut()
                        .v1_io
                        .complete(entry.req_id, AbiStatus::NotFound, 0, 0)
                }
                Err(e) => caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, map_block_err(e), 0, 0),
            }
        }
        IoOp::ResourceRead => {
            if entry.handle <= 0 || entry.offset < 0 || entry.arg0 == 0 {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::InvalidArg, 0, 0);
                return;
            }
            let start = entry.offset as u64;
            let Some(end) = start.checked_add(entry.arg0 - 1) else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::InvalidArg, 0, 0);
                return;
            };
            let Ok(range) = ByteRange::new(start, end) else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::InvalidArg, 0, 0);
                return;
            };
            let Some(bridge_ptr) = caller.data().resource_bridge else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::Unavailable, 0, 0);
                return;
            };
            // SAFETY: `HostBridgeScope` mantiene válido `resource_bridge`.
            match unsafe {
                (&mut *bridge_ptr).start_read(session, ResourceId(entry.handle as u64), range)
            } {
                Ok(req_id) => {
                    caller.data_mut().v1_io.in_flight.insert(
                        entry.req_id,
                        InFlightOp {
                            generation,
                            kind: PendingKind::ResourceRead {
                                req_id,
                                out_ptr: entry.out_ptr,
                                out_cap: entry.out_cap,
                            },
                        },
                    );
                }
                Err(e) => caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, map_block_err(e), 0, 0),
            }
        }
        IoOp::Fetch => {
            let Ok(method_u32) = u32::try_from(entry.arg0) else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::InvalidArg, 0, 0);
                return;
            };
            let Some(method) = FetchMethod::from_u32(method_u32) else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::InvalidArg, 0, 0);
                return;
            };
            let Some(url_bytes) = guest_read_vec(caller, entry.ptr as i32, entry.len as usize)
            else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::MemoryFault, 0, 0);
                return;
            };
            let Ok(url_str) = std::str::from_utf8(&url_bytes) else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::InvalidArg, 0, 0);
                return;
            };
            let Some(bridge_ptr) = caller.data().fetch_bridge else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::Unavailable, 0, 0);
                return;
            };
            // SAFETY: `HostBridgeScope` mantiene válido `fetch_bridge`.
            let url = match unsafe { (&*bridge_ptr).resolve_url(session, url_str) } {
                Ok(u) => u,
                Err(e) => {
                    caller
                        .data_mut()
                        .v1_io
                        .complete(entry.req_id, map_fetch_err(e), 0, 0);
                    return;
                }
            };
            let body = if entry.arg1 == 0 {
                Vec::new()
            } else {
                let body_ptr = entry.arg1 as u32;
                let body_len = (entry.arg1 >> 32) as usize;
                if body_len == 0 {
                    Vec::new()
                } else if body_len > FETCH_MAX_BODY_BYTES {
                    caller
                        .data_mut()
                        .v1_io
                        .complete(entry.req_id, AbiStatus::QuotaExceeded, 0, 0);
                    return;
                } else {
                    let Some(bytes) = guest_read_vec(caller, body_ptr as i32, body_len) else {
                        caller.data_mut().v1_io.complete(
                            entry.req_id,
                            AbiStatus::MemoryFault,
                            0,
                            0,
                        );
                        return;
                    };
                    bytes
                }
            };
            let req = FetchRequest {
                method,
                url,
                headers: Vec::new(),
                body,
            };
            // SAFETY: `HostBridgeScope` mantiene válido `fetch_bridge`.
            match unsafe { (&mut *bridge_ptr).start_fetch(session, req) } {
                Ok(req_id) => {
                    caller.data_mut().v1_io.in_flight.insert(
                        entry.req_id,
                        InFlightOp {
                            generation,
                            kind: PendingKind::Fetch {
                                req_id,
                                out_ptr: entry.out_ptr,
                                out_cap: entry.out_cap,
                            },
                        },
                    );
                }
                Err(e) => caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, map_fetch_err(e), 0, 0),
            }
        }
        IoOp::WsOpen => {
            let Some(url_bytes) = guest_read_vec(caller, entry.ptr as i32, entry.len as usize)
            else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::MemoryFault, 0, 0);
                return;
            };
            let Ok(url_str) = std::str::from_utf8(&url_bytes) else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::InvalidArg, 0, 0);
                return;
            };
            let Some(bridge_ptr) = caller.data().ws_bridge else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::Unavailable, 0, 0);
                return;
            };
            // SAFETY: `HostBridgeScope` mantiene válido `ws_bridge`.
            let url = match unsafe { (&*bridge_ptr).resolve_url(session, url_str) } {
                Ok(u) => u,
                Err(e) => {
                    caller
                        .data_mut()
                        .v1_io
                        .complete(entry.req_id, map_ws_err(e), 0, 0);
                    return;
                }
            };
            // SAFETY: `HostBridgeScope` mantiene válido `ws_bridge`.
            match unsafe { (&mut *bridge_ptr).open_ws(session, url) } {
                Ok(ch) => {
                    let st = caller.data_mut();
                    match st.v1_handles.insert_ws(ch) {
                        Ok(id) => st.v1_io.complete(entry.req_id, AbiStatus::Ok, id, 0),
                        Err(status) => {
                            let _ = unsafe { (&mut *bridge_ptr).close_ws(session, ch) };
                            st.v1_io.complete(entry.req_id, status, 0, 0);
                        }
                    }
                }
                Err(e) => caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, map_ws_err(e), 0, 0),
            }
        }
        IoOp::WsSend => {
            let Some(ch) = caller.data().v1_handles.get_ws(entry.handle) else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::InvalidArg, 0, 0);
                return;
            };
            let Ok(kind) = WsMessageKind::from_u8(entry.arg0 as u8) else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::InvalidArg, 0, 0);
                return;
            };
            let Some(payload) = guest_read_vec(caller, entry.ptr as i32, entry.len as usize) else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::MemoryFault, 0, 0);
                return;
            };
            let Some(bridge_ptr) = caller.data().ws_bridge else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::Unavailable, 0, 0);
                return;
            };
            let msg = match kind {
                WsMessageKind::Text => match std::str::from_utf8(&payload) {
                    Ok(_) => WsMessage::text(payload),
                    Err(_) => {
                        caller
                            .data_mut()
                            .v1_io
                            .complete(entry.req_id, AbiStatus::InvalidArg, 0, 0);
                        return;
                    }
                },
                WsMessageKind::Binary => WsMessage::binary(payload),
            };
            // SAFETY: `HostBridgeScope` mantiene válido `ws_bridge`.
            match unsafe { (&mut *bridge_ptr).send_ws(session, ch, msg) } {
                Ok(()) => caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::Ok, 0, 0),
                Err(e) => caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, map_ws_err(e), 0, 0),
            }
        }
        IoOp::WsRecv => {
            let Some(ch) = caller.data().v1_handles.get_ws(entry.handle) else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::InvalidArg, 0, 0);
                return;
            };
            let Some(bridge_ptr) = caller.data().ws_bridge else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::Unavailable, 0, 0);
                return;
            };
            // SAFETY: `HostBridgeScope` mantiene válido `ws_bridge`.
            match unsafe { (&mut *bridge_ptr).recv_ws(session, ch, entry.out_cap as usize) } {
                Ok(WsPoll::Pending) => {
                    caller
                        .data_mut()
                        .v1_io
                        .complete(entry.req_id, AbiStatus::Busy, 0, 0)
                }
                Ok(WsPoll::Closed) => {
                    caller
                        .data_mut()
                        .v1_io
                        .complete(entry.req_id, AbiStatus::Closed, 0, 0)
                }
                Ok(WsPoll::Message(msg)) => {
                    let (kind_tag, bytes) = (msg.kind as u64, msg.payload);
                    if bytes.len() > entry.out_cap as usize {
                        caller.data_mut().v1_io.complete(
                            entry.req_id,
                            AbiStatus::QuotaExceeded,
                            bytes.len() as i64,
                            kind_tag,
                        );
                    } else if !guest_write_slice(caller, entry.out_ptr as i32, &bytes) {
                        caller.data_mut().v1_io.complete(
                            entry.req_id,
                            AbiStatus::MemoryFault,
                            0,
                            0,
                        );
                    } else {
                        caller.data_mut().v1_io.complete(
                            entry.req_id,
                            AbiStatus::Ok,
                            bytes.len() as i64,
                            kind_tag,
                        );
                    }
                }
                Err(e) => caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, map_ws_err(e), 0, 0),
            }
        }
        IoOp::AudioOpen => {
            let Some(cfg) = guest_read_vec(caller, entry.ptr as i32, entry.len as usize) else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::MemoryFault, 0, 0);
                return;
            };
            if cfg.len() != 16 {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::InvalidArg, 0, 0);
                return;
            }
            let (Some(rate), Some(ch), Some(fmt_raw), Some(ring)) = (
                read_u32_le(&cfg, 0),
                read_u32_le(&cfg, 4),
                read_u32_le(&cfg, 8),
                read_u32_le(&cfg, 12),
            ) else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::InvalidArg, 0, 0);
                return;
            };
            let (Ok(channels), Some(sample_fmt)) =
                (u8::try_from(ch), AudioSampleFormat::from_u32(fmt_raw))
            else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::InvalidArg, 0, 0);
                return;
            };
            let Ok(format) = AudioFormat::new(rate, channels, sample_fmt) else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::InvalidArg, 0, 0);
                return;
            };
            let Some(bridge_ptr) = caller.data().audio_bridge else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::Unavailable, 0, 0);
                return;
            };
            // SAFETY: `HostBridgeScope` mantiene válido `audio_bridge`.
            match unsafe { (&mut *bridge_ptr).open_stream(session, format, ring as usize) } {
                Ok(stream) => {
                    let st = caller.data_mut();
                    match st.v1_handles.insert_audio(stream) {
                        Ok(id) => st.v1_io.complete(entry.req_id, AbiStatus::Ok, id, 0),
                        Err(status) => {
                            let _ = unsafe { (&mut *bridge_ptr).close_stream(session, stream) };
                            st.v1_io.complete(entry.req_id, status, 0, 0);
                        }
                    }
                }
                Err(e) => caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, map_audio_err(e), 0, 0),
            }
        }
        IoOp::MediaOpenFile => {
            let Some(bridge_ptr) = caller.data().media_bridge else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::Unavailable, 0, 0);
                return;
            };
            let picked = caller.data().v1_handles.get_file(entry.handle);
            let res = if let Some((fh, rights)) = picked {
                if !rights.can_read() {
                    caller.data_mut().v1_io.complete(
                        entry.req_id,
                        AbiStatus::PermissionDenied,
                        0,
                        0,
                    );
                    return;
                }
                // SAFETY: `HostBridgeScope` mantiene válido `media_bridge`.
                unsafe { (&mut *bridge_ptr).open_file(session, fh) }
            } else if entry.handle > 0 {
                // SAFETY: `HostBridgeScope` mantiene válido `media_bridge`.
                unsafe { (&mut *bridge_ptr).open(session, entry.handle as u64) }
            } else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::InvalidArg, 0, 0);
                return;
            };
            match res {
                Ok(mh) => {
                    let st = caller.data_mut();
                    match st.v1_handles.insert_media(mh) {
                        Ok(id) => st.v1_io.complete(entry.req_id, AbiStatus::Ok, id, 0),
                        Err(status) => {
                            let _ = unsafe { (&mut *bridge_ptr).close(session, mh) };
                            st.v1_io.complete(entry.req_id, status, 0, 0);
                        }
                    }
                }
                Err(e) => caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, map_media_err(e), 0, 0),
            }
        }
        IoOp::MediaOpenUrl => {
            let Some(url_bytes) = guest_read_vec(caller, entry.ptr as i32, entry.len as usize)
            else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::MemoryFault, 0, 0);
                return;
            };
            let Ok(url) = std::str::from_utf8(&url_bytes) else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::InvalidArg, 0, 0);
                return;
            };
            let Some(bridge_ptr) = caller.data().media_bridge else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::Unavailable, 0, 0);
                return;
            };
            // SAFETY: `HostBridgeScope` mantiene válido `media_bridge`.
            match unsafe { (&mut *bridge_ptr).open_url(session, url) } {
                Ok(mh) => {
                    let st = caller.data_mut();
                    match st.v1_handles.insert_media(mh) {
                        Ok(id) => st.v1_io.complete(entry.req_id, AbiStatus::Ok, id, 0),
                        Err(status) => {
                            let _ = unsafe { (&mut *bridge_ptr).close(session, mh) };
                            st.v1_io.complete(entry.req_id, status, 0, 0);
                        }
                    }
                }
                Err(e) => caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, map_media_err(e), 0, 0),
            }
        }
        IoOp::MediaDecodeImage => {
            let Some(encoded) = guest_read_vec(caller, entry.ptr as i32, entry.len as usize) else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::MemoryFault, 0, 0);
                return;
            };
            let Some(bridge_ptr) = caller.data().media_bridge else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::Unavailable, 0, 0);
                return;
            };
            // SAFETY: `HostBridgeScope` mantiene válido `media_bridge`.
            match unsafe {
                (&mut *bridge_ptr).decode_image(
                    session,
                    &encoded,
                    entry.arg0 as u32,
                    entry.arg1 as u32,
                )
            } {
                Ok((w, h, rgba)) => {
                    if rgba.len() > entry.out_cap as usize {
                        caller.data_mut().v1_io.complete(
                            entry.req_id,
                            AbiStatus::QuotaExceeded,
                            rgba.len() as i64,
                            (w as u64) | ((h as u64) << 32),
                        );
                    } else if !guest_write_slice(caller, entry.out_ptr as i32, &rgba) {
                        caller.data_mut().v1_io.complete(
                            entry.req_id,
                            AbiStatus::MemoryFault,
                            0,
                            0,
                        );
                    } else {
                        caller.data_mut().v1_io.complete(
                            entry.req_id,
                            AbiStatus::Ok,
                            rgba.len() as i64,
                            (w as u64) | ((h as u64) << 32),
                        );
                    }
                }
                Err(e) => caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, map_media_err(e), 0, 0),
            }
        }
        IoOp::MediaSeek => {
            let Some(mh) = caller.data().v1_handles.get_media(entry.handle) else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::InvalidArg, 0, 0);
                return;
            };
            let Some(bridge_ptr) = caller.data().media_bridge else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::Unavailable, 0, 0);
                return;
            };
            // SAFETY: `HostBridgeScope` mantiene válido `media_bridge`.
            match unsafe { (&mut *bridge_ptr).seek(session, mh, entry.arg0) } {
                Ok(new_gen) => caller.data_mut().v1_io.complete(
                    entry.req_id,
                    AbiStatus::Ok,
                    new_gen.0 as i64,
                    0,
                ),
                Err(e) => caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, map_media_err(e), 0, 0),
            }
        }
        IoOp::GpuReadBuffer => {
            let Some((gh, _)) = caller.data().v1_handles.get_gpu(entry.handle) else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::InvalidArg, 0, 0);
                return;
            };
            let Some(bridge_ptr) = caller.data().gpu_bridge else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::Unavailable, 0, 0);
                return;
            };
            let Ok(off) = usize::try_from(entry.offset) else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::InvalidArg, 0, 0);
                return;
            };
            let len = entry.out_cap as usize;
            // SAFETY: `HostBridgeScope` mantiene válido `gpu_bridge`.
            match unsafe { (&mut *bridge_ptr).read_buffer_start(session, gh, off, len) } {
                Ok(read_id) => {
                    caller.data_mut().v1_io.in_flight.insert(
                        entry.req_id,
                        InFlightOp {
                            generation,
                            kind: PendingKind::GpuRead {
                                read_id,
                                out_ptr: entry.out_ptr,
                                out_cap: entry.out_cap,
                            },
                        },
                    );
                }
                Err(e) => caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, map_gpu_err(e), 0, 0),
            }
        }
        IoOp::GpuReadTexture => {
            let Some((gh, readonly)) = caller.data().v1_handles.get_gpu(entry.handle) else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::InvalidArg, 0, 0);
                return;
            };
            if readonly {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::PermissionDenied, 0, 0);
                return;
            }
            let Some(bridge_ptr) = caller.data().gpu_bridge else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::Unavailable, 0, 0);
                return;
            };
            let region = GpuTextureRegion {
                x: entry.arg0 as u32,
                y: (entry.arg0 >> 32) as u32,
                width: entry.arg1 as u32,
                height: (entry.arg1 >> 32) as u32,
            };
            // SAFETY: `HostBridgeScope` mantiene válido `gpu_bridge`.
            match unsafe { (&mut *bridge_ptr).read_texture_start(session, gh, region) } {
                Ok(read_id) => {
                    caller.data_mut().v1_io.in_flight.insert(
                        entry.req_id,
                        InFlightOp {
                            generation,
                            kind: PendingKind::GpuRead {
                                read_id,
                                out_ptr: entry.out_ptr,
                                out_cap: entry.out_cap,
                            },
                        },
                    );
                }
                Err(e) => caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, map_gpu_err(e), 0, 0),
            }
        }
        IoOp::GpuUploadFromFile => {
            let Some((fh, rights)) = caller.data().v1_handles.get_file(entry.handle) else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::InvalidArg, 0, 0);
                return;
            };
            if !rights.can_read() || entry.offset < 0 {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::PermissionDenied, 0, 0);
                return;
            }
            let Some((gh, readonly)) = caller.data().v1_handles.get_gpu(entry.arg0 as i64) else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::InvalidArg, 0, 0);
                return;
            };
            if readonly {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::PermissionDenied, 0, 0);
                return;
            }
            let Some(bridge_ptr) = caller.data().gpu_bridge else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::Unavailable, 0, 0);
                return;
            };
            let gpu_off = entry.arg1 as usize;
            let len = entry.len as usize;
            // SAFETY: `HostBridgeScope` mantiene válido `gpu_bridge`.
            match unsafe {
                (&mut *bridge_ptr).upload_from_file(
                    session,
                    fh,
                    entry.offset as u64,
                    gh,
                    gpu_off,
                    len,
                )
            } {
                Ok(()) => {
                    caller
                        .data_mut()
                        .v1_io
                        .complete(entry.req_id, AbiStatus::Ok, len as i64, 0)
                }
                Err(e) => {
                    caller
                        .data_mut()
                        .v1_io
                        .complete(entry.req_id, map_gpu_upload_err(e), 0, 0)
                }
            }
        }
        IoOp::GpuWaitTicket => {
            if caller.data().gpu_bridge.is_none() {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::Unavailable, 0, 0);
                return;
            }
            caller.data_mut().v1_io.in_flight.insert(
                entry.req_id,
                InFlightOp {
                    generation,
                    kind: PendingKind::GpuWaitTicket {
                        ticket: GpuTicket(entry.arg0),
                    },
                },
            );
        }
        IoOp::StorageGet => {
            let Some(key_bytes) = guest_read_vec(caller, entry.ptr as i32, entry.len as usize)
            else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::MemoryFault, 0, 0);
                return;
            };
            let Ok(key) = std::str::from_utf8(&key_bytes) else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::InvalidArg, 0, 0);
                return;
            };
            let Some(bridge_ptr) = caller.data().storage_bridge else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::Unavailable, 0, 0);
                return;
            };
            // SAFETY: `HostBridgeScope` mantiene válido `storage_bridge`.
            match unsafe { (&*bridge_ptr).get(session, key) } {
                Ok(Some(val)) => {
                    if val.len() > entry.out_cap as usize {
                        caller.data_mut().v1_io.complete(
                            entry.req_id,
                            AbiStatus::QuotaExceeded,
                            val.len() as i64,
                            0,
                        );
                    } else if !guest_write_slice(caller, entry.out_ptr as i32, &val) {
                        caller.data_mut().v1_io.complete(
                            entry.req_id,
                            AbiStatus::MemoryFault,
                            0,
                            0,
                        );
                    } else {
                        caller.data_mut().v1_io.complete(
                            entry.req_id,
                            AbiStatus::Ok,
                            val.len() as i64,
                            0,
                        );
                    }
                }
                Ok(None) => {
                    caller
                        .data_mut()
                        .v1_io
                        .complete(entry.req_id, AbiStatus::NotFound, 0, 0)
                }
                Err(e) => caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, map_storage_err(e), 0, 0),
            }
        }
        IoOp::StorageSet => {
            let Some(key_bytes) = guest_read_vec(caller, entry.ptr as i32, entry.len as usize)
            else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::MemoryFault, 0, 0);
                return;
            };
            let Ok(key) = std::str::from_utf8(&key_bytes) else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::InvalidArg, 0, 0);
                return;
            };
            let Some(val) = guest_read_vec(caller, entry.out_ptr as i32, entry.out_cap as usize)
            else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::MemoryFault, 0, 0);
                return;
            };
            let Some(bridge_ptr) = caller.data().storage_bridge else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::Unavailable, 0, 0);
                return;
            };
            // SAFETY: `HostBridgeScope` mantiene válido `storage_bridge`.
            match unsafe { (&mut *bridge_ptr).set(session, key, &val) } {
                Ok(()) => caller.data_mut().v1_io.complete(
                    entry.req_id,
                    AbiStatus::Ok,
                    val.len() as i64,
                    0,
                ),
                Err(e) => caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, map_storage_err(e), 0, 0),
            }
        }
        IoOp::StorageDelete => {
            let Some(key_bytes) = guest_read_vec(caller, entry.ptr as i32, entry.len as usize)
            else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::MemoryFault, 0, 0);
                return;
            };
            let Ok(key) = std::str::from_utf8(&key_bytes) else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::InvalidArg, 0, 0);
                return;
            };
            let Some(bridge_ptr) = caller.data().storage_bridge else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::Unavailable, 0, 0);
                return;
            };
            // SAFETY: `HostBridgeScope` mantiene válido `storage_bridge`.
            match unsafe { (&mut *bridge_ptr).delete(session, key) } {
                Ok(deleted) => caller.data_mut().v1_io.complete(
                    entry.req_id,
                    AbiStatus::Ok,
                    i64::from(deleted),
                    0,
                ),
                Err(e) => caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, map_storage_err(e), 0, 0),
            }
        }
        IoOp::ClipboardRead => {
            if !caller.data().user_activated {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::PermissionDenied, 0, 0);
                return;
            }
            let Some(bridge_ptr) = caller.data().clipboard_bridge else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::Unavailable, 0, 0);
                return;
            };
            {
                let st = caller.data_mut();
                st.user_activated = false;
                st.activation_used_in_frame = true;
            }
            // SAFETY: `HostBridgeScope` mantiene válido `clipboard_bridge`.
            match unsafe { (&*bridge_ptr).read_text(session) } {
                Ok(text) => {
                    let bytes = text.as_bytes();
                    if bytes.len() > entry.out_cap as usize {
                        caller.data_mut().v1_io.complete(
                            entry.req_id,
                            AbiStatus::QuotaExceeded,
                            bytes.len() as i64,
                            0,
                        );
                    } else if !guest_write_slice(caller, entry.out_ptr as i32, bytes) {
                        caller.data_mut().v1_io.complete(
                            entry.req_id,
                            AbiStatus::MemoryFault,
                            0,
                            0,
                        );
                    } else {
                        caller.data_mut().v1_io.complete(
                            entry.req_id,
                            AbiStatus::Ok,
                            bytes.len() as i64,
                            0,
                        );
                    }
                }
                Err(e) => caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, map_input_err(e), 0, 0),
            }
        }
        IoOp::ClipboardWrite => {
            if !caller.data().user_activated {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::PermissionDenied, 0, 0);
                return;
            }
            let Some(bytes) = guest_read_vec(caller, entry.ptr as i32, entry.len as usize) else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::MemoryFault, 0, 0);
                return;
            };
            let Ok(text) = std::str::from_utf8(&bytes) else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::InvalidArg, 0, 0);
                return;
            };
            if validate_clipboard_text(text, MAX_CLIPBOARD_BYTES).is_err() {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::InvalidArg, 0, 0);
                return;
            }
            let Some(bridge_ptr) = caller.data().clipboard_bridge else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::Unavailable, 0, 0);
                return;
            };
            {
                let st = caller.data_mut();
                st.user_activated = false;
                st.activation_used_in_frame = true;
            }
            // SAFETY: `HostBridgeScope` mantiene válido `clipboard_bridge`.
            match unsafe { (&mut *bridge_ptr).write_text(session, text) } {
                Ok(()) => caller.data_mut().v1_io.complete(
                    entry.req_id,
                    AbiStatus::Ok,
                    bytes.len() as i64,
                    0,
                ),
                Err(e) => caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, map_input_err(e), 0, 0),
            }
        }
        IoOp::LocalListen => {
            let Some(host_bytes) = guest_read_vec(caller, entry.ptr as i32, entry.len as usize)
            else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::MemoryFault, 0, 0);
                return;
            };
            let Ok(host) = std::str::from_utf8(&host_bytes) else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::InvalidArg, 0, 0);
                return;
            };
            let Ok(port) = u16::try_from(entry.arg0) else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::InvalidArg, 0, 0);
                return;
            };
            let Some(bridge_ptr) = caller.data().local_server_bridge else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::Unavailable, 0, 0);
                return;
            };
            // SAFETY: `HostBridgeScope` mantiene válido `local_server_bridge`.
            match unsafe { (&mut *bridge_ptr).listen(session, host, port) } {
                Ok(listener) => {
                    let st = caller.data_mut();
                    match st.v1_handles.insert_local_listener(listener) {
                        Ok(id) => st.v1_io.complete(entry.req_id, AbiStatus::Ok, id, 0),
                        Err(status) => {
                            let _ = unsafe { (&mut *bridge_ptr).close_listener(session, listener) };
                            st.v1_io.complete(entry.req_id, status, 0, 0);
                        }
                    }
                }
                Err(e) => {
                    caller
                        .data_mut()
                        .v1_io
                        .complete(entry.req_id, map_local_server_err(e), 0, 0)
                }
            }
        }
        IoOp::LocalAccept => {
            let Some(listener) = caller.data().v1_handles.get_local_listener(entry.handle) else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::InvalidArg, 0, 0);
                return;
            };
            let Some(bridge_ptr) = caller.data().local_server_bridge else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::Unavailable, 0, 0);
                return;
            };
            // SAFETY: `HostBridgeScope` mantiene válido `local_server_bridge`.
            match unsafe { (&mut *bridge_ptr).accept(session, listener) } {
                Ok(LocalServerAcceptPoll::None) => {
                    caller
                        .data_mut()
                        .v1_io
                        .complete(entry.req_id, AbiStatus::Busy, 0, 0)
                }
                Ok(LocalServerAcceptPoll::Accepted(conn)) => {
                    let st = caller.data_mut();
                    match st.v1_handles.insert_local_conn(conn) {
                        Ok(id) => st.v1_io.complete(entry.req_id, AbiStatus::Ok, id, 0),
                        Err(status) => {
                            let _ = unsafe { (&mut *bridge_ptr).close_conn(session, conn) };
                            st.v1_io.complete(entry.req_id, status, 0, 0);
                        }
                    }
                }
                Err(e) => {
                    caller
                        .data_mut()
                        .v1_io
                        .complete(entry.req_id, map_local_server_err(e), 0, 0)
                }
            }
        }
        IoOp::LocalRecv => {
            let Some(conn) = caller.data().v1_handles.get_local_conn(entry.handle) else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::InvalidArg, 0, 0);
                return;
            };
            let Some(bridge_ptr) = caller.data().local_server_bridge else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::Unavailable, 0, 0);
                return;
            };
            // SAFETY: `HostBridgeScope` mantiene válido `local_server_bridge`.
            match unsafe { (&mut *bridge_ptr).recv(session, conn, entry.out_cap as usize) } {
                Ok(LocalServerRecvPoll::Empty) => {
                    caller
                        .data_mut()
                        .v1_io
                        .complete(entry.req_id, AbiStatus::Busy, 0, 0)
                }
                Ok(LocalServerRecvPoll::Closed) => {
                    caller
                        .data_mut()
                        .v1_io
                        .complete(entry.req_id, AbiStatus::Closed, 0, 0)
                }
                Ok(LocalServerRecvPoll::Data(bytes)) => {
                    if bytes.len() > entry.out_cap as usize {
                        caller.data_mut().v1_io.complete(
                            entry.req_id,
                            AbiStatus::QuotaExceeded,
                            bytes.len() as i64,
                            0,
                        );
                    } else if !guest_write_slice(caller, entry.out_ptr as i32, &bytes) {
                        caller.data_mut().v1_io.complete(
                            entry.req_id,
                            AbiStatus::MemoryFault,
                            0,
                            0,
                        );
                    } else {
                        caller.data_mut().v1_io.complete(
                            entry.req_id,
                            AbiStatus::Ok,
                            bytes.len() as i64,
                            0,
                        );
                    }
                }
                Err(e) => {
                    caller
                        .data_mut()
                        .v1_io
                        .complete(entry.req_id, map_local_server_err(e), 0, 0)
                }
            }
        }
        IoOp::LocalSend => {
            let Some(conn) = caller.data().v1_handles.get_local_conn(entry.handle) else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::InvalidArg, 0, 0);
                return;
            };
            let Some(data) = guest_read_vec(caller, entry.ptr as i32, entry.len as usize) else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::MemoryFault, 0, 0);
                return;
            };
            let Some(bridge_ptr) = caller.data().local_server_bridge else {
                caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::Unavailable, 0, 0);
                return;
            };
            // SAFETY: `HostBridgeScope` mantiene válido `local_server_bridge`.
            match unsafe { (&mut *bridge_ptr).send(session, conn, &data) } {
                Ok(n) => caller
                    .data_mut()
                    .v1_io
                    .complete(entry.req_id, AbiStatus::Ok, n as i64, 0),
                Err(e) => {
                    caller
                        .data_mut()
                        .v1_io
                        .complete(entry.req_id, map_local_server_err(e), 0, 0)
                }
            }
        }
    }
}

fn poll_in_flight(caller: &mut Caller<'_, AbiHostState>) {
    let cur_gen = caller.data().v1_io.generation();
    let session = caller.data().session;
    let keys: Vec<(u64, InFlightOp)> = caller
        .data()
        .v1_io
        .in_flight
        .iter()
        .map(|(&k, &v)| (k, v))
        .collect();

    for (req_id, op) in keys {
        if op.generation != cur_gen {
            cancel_single(caller.data_mut(), req_id, false);
            caller
                .data_mut()
                .v1_io
                .complete(req_id, AbiStatus::StaleGeneration, 0, 0);
            continue;
        }
        match op.kind {
            PendingKind::FsPickFile(rights) => {
                let Some(bridge_ptr) = caller.data().fs_bridge else {
                    continue;
                };
                // SAFETY: `HostBridgeScope` mantiene válido `fs_bridge`.
                match unsafe { (&mut *bridge_ptr).poll_pick_file(session) } {
                    Ok(FilePickPoll::Pending) => {}
                    Ok(FilePickPoll::Cancelled) => {
                        let st = caller.data_mut();
                        st.v1_io.in_flight.remove(&req_id);
                        st.v1_io.complete(req_id, AbiStatus::Canceled, 0, 0);
                    }
                    Ok(FilePickPoll::Ready(fh)) => {
                        let st = caller.data_mut();
                        st.v1_io.in_flight.remove(&req_id);
                        match st.v1_handles.insert_file(fh, rights) {
                            Ok(id) => st.v1_io.complete(req_id, AbiStatus::Ok, id, 0),
                            Err(status) => {
                                let _ = unsafe { (&mut *bridge_ptr).revoke_file(session, fh) };
                                st.v1_io.complete(req_id, status, 0, 0);
                            }
                        }
                    }
                    Err(e) => {
                        let st = caller.data_mut();
                        st.v1_io.in_flight.remove(&req_id);
                        st.v1_io.complete(req_id, map_file_err(e), 0, 0);
                    }
                }
            }
            PendingKind::FsPickDir(rights) => {
                let Some(bridge_ptr) = caller.data().fs_bridge else {
                    continue;
                };
                // SAFETY: `HostBridgeScope` mantiene válido `fs_bridge`.
                match unsafe { (&mut *bridge_ptr).poll_pick_dir(session) } {
                    Ok(DirPickPoll::Pending) => {}
                    Ok(DirPickPoll::Cancelled) => {
                        let st = caller.data_mut();
                        st.v1_io.in_flight.remove(&req_id);
                        st.v1_io.complete(req_id, AbiStatus::Canceled, 0, 0);
                    }
                    Ok(DirPickPoll::Ready(dh)) => {
                        let st = caller.data_mut();
                        st.v1_io.in_flight.remove(&req_id);
                        match st.v1_handles.insert_dir(dh, rights) {
                            Ok(id) => st.v1_io.complete(req_id, AbiStatus::Ok, id, 0),
                            Err(status) => {
                                let _ = unsafe { (&mut *bridge_ptr).revoke_dir(session, dh) };
                                st.v1_io.complete(req_id, status, 0, 0);
                            }
                        }
                    }
                    Err(e) => {
                        let st = caller.data_mut();
                        st.v1_io.in_flight.remove(&req_id);
                        st.v1_io.complete(req_id, map_file_err(e), 0, 0);
                    }
                }
            }
            PendingKind::ResourceRead {
                req_id: res_req,
                out_ptr,
                out_cap,
            } => {
                let Some(bridge_ptr) = caller.data().resource_bridge else {
                    continue;
                };
                // SAFETY: `HostBridgeScope` mantiene válido `resource_bridge`.
                match unsafe { (&mut *bridge_ptr).poll_read(session, res_req, out_cap as usize) } {
                    Ok(ReadPoll::Pending) => {}
                    Ok(ReadPoll::Ready(bytes)) => {
                        caller.data_mut().v1_io.in_flight.remove(&req_id);
                        if bytes.len() > out_cap as usize {
                            caller.data_mut().v1_io.complete(
                                req_id,
                                AbiStatus::QuotaExceeded,
                                bytes.len() as i64,
                                0,
                            );
                        } else if !guest_write_slice(caller, out_ptr as i32, &bytes) {
                            caller
                                .data_mut()
                                .v1_io
                                .complete(req_id, AbiStatus::MemoryFault, 0, 0);
                        } else {
                            caller.data_mut().v1_io.complete(
                                req_id,
                                AbiStatus::Ok,
                                bytes.len() as i64,
                                0,
                            );
                        }
                    }
                    Err(e) => {
                        let st = caller.data_mut();
                        st.v1_io.in_flight.remove(&req_id);
                        st.v1_io.complete(req_id, map_block_err(e), 0, 0);
                    }
                }
            }
            PendingKind::Fetch {
                req_id: fetch_req,
                out_ptr,
                out_cap,
            } => {
                let Some(bridge_ptr) = caller.data().fetch_bridge else {
                    continue;
                };
                // SAFETY: `HostBridgeScope` mantiene válido `fetch_bridge`.
                match unsafe { (&mut *bridge_ptr).poll_fetch(session, fetch_req, out_cap as usize) }
                {
                    Ok(FetchPoll::Pending) => {}
                    Ok(FetchPoll::Ready { status, body, .. }) => {
                        caller.data_mut().v1_io.in_flight.remove(&req_id);
                        if body.len() > out_cap as usize {
                            caller.data_mut().v1_io.complete(
                                req_id,
                                AbiStatus::QuotaExceeded,
                                body.len() as i64,
                                u64::from(status),
                            );
                        } else if !guest_write_slice(caller, out_ptr as i32, &body) {
                            caller
                                .data_mut()
                                .v1_io
                                .complete(req_id, AbiStatus::MemoryFault, 0, 0);
                        } else {
                            caller.data_mut().v1_io.complete(
                                req_id,
                                AbiStatus::Ok,
                                body.len() as i64,
                                u64::from(status),
                            );
                        }
                    }
                    Ok(FetchPoll::Failed(e)) => {
                        let st = caller.data_mut();
                        st.v1_io.in_flight.remove(&req_id);
                        st.v1_io.complete(req_id, map_fetch_err(e), 0, 0);
                    }
                    Err(e) => {
                        let st = caller.data_mut();
                        st.v1_io.in_flight.remove(&req_id);
                        st.v1_io.complete(req_id, map_fetch_err(e), 0, 0);
                    }
                }
            }
            PendingKind::GpuRead {
                read_id,
                out_ptr,
                out_cap,
            } => {
                let Some(bridge_ptr) = caller.data().gpu_bridge else {
                    continue;
                };
                // SAFETY: `HostBridgeScope` mantiene válido `gpu_bridge`.
                match unsafe { (&mut *bridge_ptr).read_buffer_poll(session, read_id) } {
                    Ok(GpuReadStatus::Pending) => {}
                    Ok(GpuReadStatus::Ready) => {
                        caller.data_mut().v1_io.in_flight.remove(&req_id);
                        // SAFETY: `HostBridgeScope` mantiene válido `gpu_bridge`.
                        match unsafe {
                            (&mut *bridge_ptr).read_buffer_take(session, read_id, out_cap as usize)
                        } {
                            Ok(bytes) => {
                                if !guest_write_slice(caller, out_ptr as i32, &bytes) {
                                    caller.data_mut().v1_io.complete(
                                        req_id,
                                        AbiStatus::MemoryFault,
                                        0,
                                        0,
                                    );
                                } else {
                                    caller.data_mut().v1_io.complete(
                                        req_id,
                                        AbiStatus::Ok,
                                        bytes.len() as i64,
                                        0,
                                    );
                                }
                            }
                            Err(e) => {
                                caller
                                    .data_mut()
                                    .v1_io
                                    .complete(req_id, map_gpu_err(e), 0, 0)
                            }
                        }
                    }
                    Ok(GpuReadStatus::Failed) => {
                        let st = caller.data_mut();
                        st.v1_io.in_flight.remove(&req_id);
                        st.v1_io.complete(req_id, AbiStatus::IoError, 0, 0);
                    }
                    Err(e) => {
                        let st = caller.data_mut();
                        st.v1_io.in_flight.remove(&req_id);
                        st.v1_io.complete(req_id, map_gpu_err(e), 0, 0);
                    }
                }
            }
            PendingKind::GpuWaitTicket { ticket } => {
                let Some(bridge_ptr) = caller.data().gpu_bridge else {
                    continue;
                };
                // SAFETY: `HostBridgeScope` mantiene válido `gpu_bridge`.
                match unsafe { (&mut *bridge_ptr).poll_ticket(session, ticket) } {
                    Ok(GpuCompletionStatus::Pending) => {}
                    Ok(GpuCompletionStatus::Completed) => {
                        let st = caller.data_mut();
                        st.v1_io.in_flight.remove(&req_id);
                        st.v1_io.complete(req_id, AbiStatus::Ok, 0, ticket.0);
                    }
                    Ok(GpuCompletionStatus::Failed) => {
                        let st = caller.data_mut();
                        st.v1_io.in_flight.remove(&req_id);
                        st.v1_io.complete(req_id, AbiStatus::IoError, 0, ticket.0);
                    }
                    Ok(GpuCompletionStatus::Cancelled) => {
                        let st = caller.data_mut();
                        st.v1_io.in_flight.remove(&req_id);
                        st.v1_io.complete(req_id, AbiStatus::Canceled, 0, ticket.0);
                    }
                    Err(e) => {
                        let st = caller.data_mut();
                        st.v1_io.in_flight.remove(&req_id);
                        st.v1_io.complete(req_id, map_gpu_err(e), 0, ticket.0);
                    }
                }
            }
        }
    }
}

pub(super) fn register(linker: &mut Linker<AbiHostState>) -> Result<(), AbiError> {
    linker
        .func_wrap(
            ABI_V1_MODULE,
            "io_submit",
            |mut caller: Caller<'_, AbiHostState>, sq_ptr: i32, count_raw: i32| -> i32 {
                let count = match validate_batch_count(count_raw) {
                    Ok(n) => n,
                    Err(status) => return status.as_i32(),
                };
                let byte_len = count * SQ_ENTRY_BYTES;
                // Copia snapshot acotada ANTES de validar o despachar (anti-TOCTOU).
                let Some(snapshot) = guest_read_vec(&mut caller, sq_ptr, byte_len) else {
                    return AbiStatus::MemoryFault.as_i32();
                };
                let mut entries = Vec::with_capacity(count);
                let mut batch_ids = BTreeSet::new();
                for chunk in snapshot.chunks_exact(SQ_ENTRY_BYTES) {
                    let raw: [u8; SQ_ENTRY_BYTES] = match chunk.try_into() {
                        Ok(arr) => arr,
                        Err(_) => return AbiStatus::ProtocolError.as_i32(),
                    };
                    let entry = match SqEntry::from_le_bytes(&raw) {
                        Ok(e) => e,
                        Err(status) => return status.as_i32(),
                    };
                    if caller.data().v1_io.in_flight.contains_key(&entry.req_id)
                        || !batch_ids.insert(entry.req_id)
                    {
                        return AbiStatus::Busy.as_i32();
                    }
                    entries.push(entry);
                }
                if caller.data().v1_io.in_flight_len() + count > MAX_IO_IN_FLIGHT {
                    return AbiStatus::QuotaExceeded.as_i32();
                }
                for entry in entries {
                    dispatch_entry(&mut caller, entry);
                }
                count as i32
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_V1_MODULE,
            "io_poll",
            |mut caller: Caller<'_, AbiHostState>, cq_ptr: i32, max_raw: i32| -> i32 {
                let Ok(max_req) = usize::try_from(max_raw) else {
                    return AbiStatus::InvalidArg.as_i32();
                };
                if max_req == 0 {
                    return AbiStatus::InvalidArg.as_i32();
                }
                let max_count = max_req.min(MAX_IO_IN_FLIGHT);
                let Ok(start) = usize::try_from(cq_ptr) else {
                    return AbiStatus::MemoryFault.as_i32();
                };
                let Some(needed) = max_count.checked_mul(CQ_ENTRY_BYTES) else {
                    return AbiStatus::MemoryFault.as_i32();
                };
                let Some(end) = start.checked_add(needed) else {
                    return AbiStatus::MemoryFault.as_i32();
                };
                if end > guest_memory_len(&mut caller).unwrap_or(0) {
                    return AbiStatus::MemoryFault.as_i32();
                }

                if caller.data().v1_io.completions.len() < max_count {
                    poll_in_flight(&mut caller);
                }

                let mut written = 0usize;
                while written < max_count {
                    let Some(cq) = caller.data_mut().v1_io.completions.pop_front() else {
                        break;
                    };
                    let bytes = cq.to_le_bytes();
                    let offset = cq_ptr + (written * CQ_ENTRY_BYTES) as i32;
                    if !guest_write_slice(&mut caller, offset, &bytes) {
                        return AbiStatus::MemoryFault.as_i32();
                    }
                    written += 1;
                }
                written as i32
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    linker
        .func_wrap(
            ABI_V1_MODULE,
            "io_cancel",
            |mut caller: Caller<'_, AbiHostState>, req_id: i64| -> i32 {
                cancel_single(caller.data_mut(), req_id as u64, true).as_i32()
            },
        )
        .map_err(|_| AbiError::ExecutionFailed)?;

    Ok(())
}
