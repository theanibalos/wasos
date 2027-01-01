use super::super::validate::AbiVersion;
use super::super::{AbiInstance, EpochTicker, ValidatedAbiModule};
use std::collections::BTreeMap;
use wasos_abi::{
    ABI_V1_MODULE, AbiStatus, CQ_ENTRY_BYTES, CqEntry, GpuCreateKind, IoOp, MAX_IO_BATCH,
    MAX_IO_IN_FLIGHT, MediaCtrlOp, SQ_ENTRY_BYTES, SqEntry,
};
use wasos_protocol::{
    AbiError, AbiEvent, AbiEventKind, AbiLimits, DirHandle, FileError, FileHandle, FilePickPoll,
    FileRights, FsBridge, GpuBridge, GpuBufferUsage, GpuCompletionStatus, GpuEffectiveCaps,
    GpuError, GpuHandle, GpuPipelineDesc, GpuTextureDesc, GpuTicket, MediaAbiBridge,
    MediaAbiFrameMeta, MediaAbiInfo, MediaAbiVideoPlanes, MediaError, MediaFrameLeaseId,
    MediaGeneration, MediaPollStatus, MediaStreamState, SessionId, StorageAbiBridge, StorageError,
};

fn compile(wat_src: &str) -> Vec<u8> {
    wat::parse_str(wat_src).expect("WAT válido")
}

#[derive(Default)]
struct FakeStorage {
    data: BTreeMap<String, Vec<u8>>,
}

impl StorageAbiBridge for FakeStorage {
    fn get(&self, _session: SessionId, key: &str) -> Result<Option<Vec<u8>>, StorageError> {
        Ok(self.data.get(key).cloned())
    }
    fn set(&mut self, _session: SessionId, key: &str, value: &[u8]) -> Result<(), StorageError> {
        self.data.insert(key.to_owned(), value.to_vec());
        Ok(())
    }
    fn delete(&mut self, _session: SessionId, key: &str) -> Result<bool, StorageError> {
        Ok(self.data.remove(key).is_some())
    }
}

#[derive(Default)]
struct FakeFs {
    pending_pick: bool,
    cancel_calls: usize,
    revoked_files: Vec<FileHandle>,
}

impl FsBridge for FakeFs {
    fn pick_file(
        &mut self,
        _session: SessionId,
        _rights: FileRights,
    ) -> Result<FileHandle, FileError> {
        Ok(FileHandle {
            id: 1,
            generation: 1,
        })
    }
    fn start_pick_file(
        &mut self,
        _session: SessionId,
        _rights: FileRights,
    ) -> Result<FilePickPoll, FileError> {
        self.pending_pick = true;
        Ok(FilePickPoll::Pending)
    }
    fn poll_pick_file(&mut self, _session: SessionId) -> Result<FilePickPoll, FileError> {
        if self.pending_pick {
            Ok(FilePickPoll::Pending)
        } else {
            Err(FileError::NotFound)
        }
    }
    fn cancel_pick_file(&mut self, _session: SessionId) -> Result<bool, FileError> {
        let was = self.pending_pick;
        self.pending_pick = false;
        self.cancel_calls += 1;
        Ok(was)
    }
    fn read_file(&self, _session: SessionId, _handle: FileHandle) -> Result<Vec<u8>, FileError> {
        Ok(b"hello".to_vec())
    }
    fn read_file_range(
        &self,
        _session: SessionId,
        _handle: FileHandle,
        _offset: u64,
        _len: usize,
    ) -> Result<Vec<u8>, FileError> {
        Ok(b"he".to_vec())
    }
    fn write_file(
        &mut self,
        _session: SessionId,
        _handle: FileHandle,
        _data: &[u8],
    ) -> Result<(), FileError> {
        Ok(())
    }
    fn export_file(
        &mut self,
        _session: SessionId,
        _handle: FileHandle,
        _data: &[u8],
    ) -> Result<(), FileError> {
        Ok(())
    }
    fn revoke_file(&mut self, _session: SessionId, handle: FileHandle) -> Result<(), FileError> {
        self.revoked_files.push(handle);
        Ok(())
    }
    fn revoke_dir(&mut self, _session: SessionId, _dir: DirHandle) -> Result<(), FileError> {
        Ok(())
    }
}

#[derive(Default)]
struct FakeGpu {
    next_id: u32,
    destroyed: Vec<GpuHandle>,
    writes: usize,
    copies: usize,
    submits: usize,
}

impl FakeGpu {
    fn alloc(&mut self) -> GpuHandle {
        self.next_id += 1;
        GpuHandle(self.next_id)
    }
}

impl GpuBridge for FakeGpu {
    fn effective_caps(&self, _session: SessionId) -> GpuEffectiveCaps {
        GpuEffectiveCaps::unavailable(7)
    }
    fn submit_commands_tracked(
        &mut self,
        _session: SessionId,
        _cmd_bytes: &[u8],
    ) -> Result<GpuTicket, GpuError> {
        self.submits += 1;
        Ok(GpuTicket(42))
    }
    fn poll_ticket(
        &mut self,
        _session: SessionId,
        _ticket: GpuTicket,
    ) -> Result<GpuCompletionStatus, GpuError> {
        Ok(GpuCompletionStatus::Pending)
    }
    fn create_buffer(
        &mut self,
        _session: SessionId,
        _usage: GpuBufferUsage,
        _size: usize,
    ) -> Result<GpuHandle, GpuError> {
        Ok(self.alloc())
    }
    fn write_buffer(
        &mut self,
        _session: SessionId,
        _handle: GpuHandle,
        _offset: usize,
        _data: &[u8],
    ) -> Result<(), GpuError> {
        self.writes += 1;
        Ok(())
    }
    fn create_texture(
        &mut self,
        _session: SessionId,
        _desc: GpuTextureDesc,
    ) -> Result<GpuHandle, GpuError> {
        Ok(self.alloc())
    }
    fn write_texture(
        &mut self,
        _session: SessionId,
        _handle: GpuHandle,
        _bytes_per_row: u32,
        _data: &[u8],
    ) -> Result<(), GpuError> {
        self.writes += 1;
        Ok(())
    }
    fn copy_buffer(
        &mut self,
        _session: SessionId,
        _src: GpuHandle,
        _src_offset: usize,
        _dst: GpuHandle,
        _dst_offset: usize,
        _len: usize,
    ) -> Result<(), GpuError> {
        self.copies += 1;
        Ok(())
    }
    fn create_texture_pipeline(
        &mut self,
        _session: SessionId,
        _desc: GpuPipelineDesc,
        _planes: &[GpuHandle],
    ) -> Result<GpuHandle, GpuError> {
        Ok(self.alloc())
    }
    fn create_render_target(
        &mut self,
        _session: SessionId,
        _desc: GpuTextureDesc,
    ) -> Result<GpuHandle, GpuError> {
        Ok(self.alloc())
    }
    fn create_bind_group(
        &mut self,
        _session: SessionId,
        _entries: &[wasos_protocol::GpuBindGroupEntry],
    ) -> Result<GpuHandle, GpuError> {
        Ok(self.alloc())
    }
    fn create_bind_group_pipeline(
        &mut self,
        _session: SessionId,
        _desc: GpuPipelineDesc,
        _bind_groups: &[GpuHandle],
    ) -> Result<GpuHandle, GpuError> {
        Ok(self.alloc())
    }
    fn create_compute_pipeline(
        &mut self,
        _session: SessionId,
        _shader: GpuHandle,
        _entry_point: &str,
        _bind_groups: &[GpuHandle],
    ) -> Result<GpuHandle, GpuError> {
        Ok(self.alloc())
    }
    fn create_shader(&mut self, _session: SessionId, _wgsl: &str) -> Result<GpuHandle, GpuError> {
        Ok(self.alloc())
    }
    fn create_pipeline(
        &mut self,
        _session: SessionId,
        _desc: GpuPipelineDesc,
    ) -> Result<GpuHandle, GpuError> {
        Ok(self.alloc())
    }
    fn submit_commands(&mut self, _session: SessionId, _cmd_bytes: &[u8]) -> Result<(), GpuError> {
        self.submits += 1;
        Ok(())
    }
    fn destroy_handle(&mut self, _session: SessionId, handle: GpuHandle) -> Result<(), GpuError> {
        self.destroyed.push(handle);
        Ok(())
    }
}

#[derive(Default)]
struct FakeMedia {
    paused: bool,
    volume: u8,
    closed: Vec<u64>,
}

impl MediaAbiBridge for FakeMedia {
    fn open(&mut self, _session: SessionId, _source_handle: u64) -> Result<u64, MediaError> {
        Ok(11)
    }
    fn info(&self, _session: SessionId, _handle: u64) -> Result<MediaAbiInfo, MediaError> {
        Ok(MediaAbiInfo {
            state: MediaStreamState::Playing,
            has_video: true,
            has_audio: true,
            eof: false,
            width: 320,
            height: 240,
            sample_rate_hz: 48_000,
            channels: 2,
            position_ms: 100,
            duration_ms: Some(1000),
            generation: MediaGeneration(1),
        })
    }
    fn video_planes(
        &mut self,
        _session: SessionId,
        _handle: u64,
    ) -> Result<Option<MediaAbiVideoPlanes>, MediaError> {
        Ok(Some(MediaAbiVideoPlanes {
            y_handle: 901,
            u_handle: 902,
            v_handle: 903,
            width: 320,
            height: 240,
        }))
    }
    fn set_paused(
        &mut self,
        _session: SessionId,
        _handle: u64,
        paused: bool,
    ) -> Result<(), MediaError> {
        self.paused = paused;
        Ok(())
    }
    fn set_volume(
        &mut self,
        _session: SessionId,
        _handle: u64,
        volume_pct: u8,
    ) -> Result<(), MediaError> {
        self.volume = volume_pct;
        Ok(())
    }
    fn seek(
        &mut self,
        _session: SessionId,
        _handle: u64,
        _position_ms: u64,
    ) -> Result<MediaGeneration, MediaError> {
        Ok(MediaGeneration(2))
    }
    fn poll_frame(
        &mut self,
        _session: SessionId,
        _handle: u64,
    ) -> Result<MediaAbiFrameMeta, MediaError> {
        Ok(MediaAbiFrameMeta {
            status: MediaPollStatus::Ready,
            generation: MediaGeneration(1),
            pts_ms: 33,
            kind: wasos_protocol::MediaTrackKind::Video,
            lease_id: MediaFrameLeaseId(55),
        })
    }
    fn release_frame(
        &mut self,
        _session: SessionId,
        _handle: u64,
        _lease_id: MediaFrameLeaseId,
        _generation: MediaGeneration,
    ) -> Result<(), MediaError> {
        Ok(())
    }
    fn close(&mut self, _session: SessionId, handle: u64) -> Result<(), MediaError> {
        self.closed.push(handle);
        Ok(())
    }
}

#[test]
fn abi_v1_validator_accepts_valid_and_rejects_invalid() {
    let valid_all_20 = compile(&format!(
        r#"(module
            (import "{ABI_V1_MODULE}" "io_submit" (func (param i32 i32) (result i32)))
            (import "{ABI_V1_MODULE}" "io_poll" (func (param i32 i32) (result i32)))
            (import "{ABI_V1_MODULE}" "io_cancel" (func (param i64) (result i32)))
            (import "{ABI_V1_MODULE}" "handle_close" (func (param i64) (result i32)))
            (import "{ABI_V1_MODULE}" "surface_present" (func (param i32 i32 i32) (result i32)))
            (import "{ABI_V1_MODULE}" "input_poll" (func (param i32) (result i32)))
            (import "{ABI_V1_MODULE}" "input_capture" (func (param i32) (result i32)))
            (import "{ABI_V1_MODULE}" "gamepad_state" (func (param i32 i32) (result i32)))
            (import "{ABI_V1_MODULE}" "time_now_ms" (func (result i64)))
            (import "{ABI_V1_MODULE}" "random_get" (func (param i32 i32) (result i32)))
            (import "{ABI_V1_MODULE}" "log" (func (param i32 i32) (result i32)))
            (import "{ABI_V1_MODULE}" "nav_request" (func (param i32 i32 i32) (result i32)))
            (import "{ABI_V1_MODULE}" "gpu_caps" (func (param i32 i32) (result i32)))
            (import "{ABI_V1_MODULE}" "gpu_create" (func (param i32 i32 i32) (result i64)))
            (import "{ABI_V1_MODULE}" "gpu_write" (func (param i64 i64 i32 i32 i32 i32) (result i32)))
            (import "{ABI_V1_MODULE}" "gpu_copy" (func (param i64 i64 i32 i32) (result i32)))
            (import "{ABI_V1_MODULE}" "gpu_submit" (func (param i32 i32 i32) (result i64)))
            (import "{ABI_V1_MODULE}" "audio_write_pcm" (func (param i64 i32 i32) (result i32)))
            (import "{ABI_V1_MODULE}" "audio_clock_ms" (func (param i64) (result i64)))
            (import "{ABI_V1_MODULE}" "media_ctrl" (func (param i64 i32 i64 i32 i32) (result i32)))
            (memory (export "memory") 1)
            (func (export "wasos_init") (param i32 i32))
            (func (export "wasos_frame") (param i32))
        )"#
    ));
    let validated = ValidatedAbiModule::parse(&valid_all_20).expect("wasos_v1 válido");
    assert_eq!(validated.abi_version(), AbiVersion::V1);

    // Import desconocido en wasos_v1
    let unknown_import = compile(&format!(
        r#"(module
            (import "{ABI_V1_MODULE}" "gpu_create_buffer" (func (param i32 i32) (result i32)))
            (memory (export "memory") 1)
            (func (export "wasos_init") (param i32 i32))
            (func (export "wasos_frame") (param i32))
        )"#
    ));
    assert_eq!(
        ValidatedAbiModule::parse(&unknown_import).unwrap_err(),
        AbiError::ForbiddenImport
    );

    // Firma incorrecta
    let bad_sig = compile(&format!(
        r#"(module
            (import "{ABI_V1_MODULE}" "handle_close" (func (param i32) (result i32)))
            (memory (export "memory") 1)
            (func (export "wasos_init") (param i32 i32))
            (func (export "wasos_frame") (param i32))
        )"#
    ));
    assert_eq!(
        ValidatedAbiModule::parse(&bad_sig).unwrap_err(),
        AbiError::ForbiddenImport
    );

    // Mezcla prohibida wasos_v0 + wasos_v1
    let mixed = compile(&format!(
        r#"(module
            (import "{ABI_V1_MODULE}" "time_now_ms" (func (result i64)))
            (import "wasos_v0" "log" (func (param i32 i32) (result i32)))
            (memory (export "memory") 1)
            (func (export "wasos_init") (param i32 i32))
            (func (export "wasos_frame") (param i32))
        )"#
    ));
    assert_eq!(
        ValidatedAbiModule::parse(&mixed).unwrap_err(),
        AbiError::ForbiddenImport
    );
}

#[test]
fn abi_v1_io_queue_valid_and_adversarial() {
    let guest = compile(&format!(
        r#"(module
            (import "{ABI_V1_MODULE}" "io_submit" (func $io_submit (param i32 i32) (result i32)))
            (import "{ABI_V1_MODULE}" "io_poll" (func $io_poll (param i32 i32) (result i32)))
            (import "{ABI_V1_MODULE}" "io_cancel" (func $io_cancel (param i64) (result i32)))
            (import "{ABI_V1_MODULE}" "input_poll" (func $input_poll (param i32) (result i32)))
            (memory (export "memory") 2)
            (data (i32.const 1024) "clave")
            (data (i32.const 1040) "valor")
            (func (export "wasos_init") (param i32 i32))
            (func (export "wasos_frame") (param i32)
                ;; Consume activación de mouse para FsPickFile
                (drop (call $input_poll (i32.const 0)))
                ;; Envía lote SQ en offset 4096 (2 entradas: StorageSet + StorageGet)
                (drop (call $io_submit (i32.const 4096) (i32.const 2)))
                ;; Recoge CQ en offset 8192
                (drop (call $io_poll (i32.const 8192) (i32.const 4)))
                ;; Rechazo de count=0 y count>MAX_IO_BATCH
                (i32.store (i32.const 12000) (call $io_submit (i32.const 4096) (i32.const 0)))
                (i32.store (i32.const 12004) (call $io_submit (i32.const 4096) (i32.const 33)))
                ;; Rechazo de OOB memory
                (i32.store (i32.const 12008) (call $io_submit (i32.const 131040) (i32.const 1)))
                ;; Envía FsPickFile pendiente (req_id=99) en offset 4224 y lo cancela
                (drop (call $io_submit (i32.const 4224) (i32.const 1)))
                (i32.store (i32.const 12012) (call $io_cancel (i64.const 99)))
                (i32.store (i32.const 12016) (call $io_cancel (i64.const 99)))
            )
        )"#
    ));

    let limits = AbiLimits::default();
    let validated = ValidatedAbiModule::parse_with_limits(&guest, &limits).unwrap();
    let engine = AbiInstance::build_engine(&limits).unwrap();
    let ticker = EpochTicker::new().unwrap();
    let (module, _, _) =
        AbiInstance::compile_or_deserialize_module(&engine, &validated, None, false).unwrap();
    let mut storage = FakeStorage::default();
    let mut fs = FakeFs::default();
    let mut inst = AbiInstance::instantiate_module_with_threads(
        SessionId(1),
        &engine,
        &module,
        false,
        limits,
        64,
        64,
        None,
        None,
        None,
        None,
        None,
        Some(&mut fs),
        None,
        None,
        Some(&mut storage),
        &ticker,
        None,
    )
    .unwrap();

    // Pre-carga las 3 SqEntry en la memoria del guest
    let sq_set = SqEntry {
        req_id: 1,
        op: IoOp::StorageSet.as_u16(),
        flags: 0,
        reserved: 0,
        handle: 0,
        offset: 0,
        arg0: 0,
        arg1: 0,
        ptr: 1024,
        len: 5,
        out_ptr: 1040,
        out_cap: 5,
    };
    let sq_get = SqEntry {
        req_id: 2,
        op: IoOp::StorageGet.as_u16(),
        flags: 0,
        reserved: 0,
        handle: 0,
        offset: 0,
        arg0: 0,
        arg1: 0,
        ptr: 1024,
        len: 5,
        out_ptr: 2048,
        out_cap: 16,
    };
    let sq_pick = SqEntry {
        req_id: 99,
        op: IoOp::FsPickFile.as_u16(),
        flags: 0,
        reserved: 0,
        handle: 0,
        offset: 0,
        arg0: FileRights::Read.as_u32() as u64,
        arg1: 0,
        ptr: 0,
        len: 0,
        out_ptr: 0,
        out_cap: 0,
    };
    inst.memory
        .unwrap()
        .write(&mut inst.store, 4096, &sq_set.to_le_bytes())
        .unwrap();
    inst.memory
        .unwrap()
        .write(
            &mut inst.store,
            4096 + SQ_ENTRY_BYTES,
            &sq_get.to_le_bytes(),
        )
        .unwrap();
    inst.memory
        .unwrap()
        .write(&mut inst.store, 4224, &sq_pick.to_le_bytes())
        .unwrap();

    let ev = AbiEvent {
        kind: AbiEventKind::MouseDown,
        a: 10,
        b: 10,
        c: 0,
    };
    inst.step_frame_with_storage(
        16,
        100,
        vec![ev],
        None,
        None,
        None,
        None,
        None,
        Some(&mut fs),
        None,
        None,
        Some(&mut storage),
    )
    .unwrap();

    let mem = inst.memory.unwrap();
    let mut cq0_raw = [0u8; CQ_ENTRY_BYTES];
    let mut cq1_raw = [0u8; CQ_ENTRY_BYTES];
    mem.read(&inst.store, 8192, &mut cq0_raw).unwrap();
    mem.read(&inst.store, 8192 + CQ_ENTRY_BYTES, &mut cq1_raw)
        .unwrap();
    let cq0 = CqEntry::from_le_bytes(&cq0_raw).unwrap();
    let cq1 = CqEntry::from_le_bytes(&cq1_raw).unwrap();
    assert_eq!(cq0.req_id, 1);
    assert_eq!(cq0.status, AbiStatus::Ok.as_i32());
    assert_eq!(cq1.req_id, 2);
    assert_eq!(cq1.status, AbiStatus::Ok.as_i32());
    assert_eq!(cq1.value, 5);

    let mut out_val = [0u8; 5];
    mem.read(&inst.store, 2048, &mut out_val).unwrap();
    assert_eq!(&out_val, b"valor");

    let mut res_bytes = [0u8; 20];
    mem.read(&inst.store, 12000, &mut res_bytes).unwrap();
    let r_zero = i32::from_le_bytes(res_bytes[0..4].try_into().unwrap());
    let r_over = i32::from_le_bytes(res_bytes[4..8].try_into().unwrap());
    let r_oob = i32::from_le_bytes(res_bytes[8..12].try_into().unwrap());
    let r_cancel1 = i32::from_le_bytes(res_bytes[12..16].try_into().unwrap());
    let r_cancel2 = i32::from_le_bytes(res_bytes[16..20].try_into().unwrap());
    assert_eq!(r_zero, AbiStatus::InvalidArg.as_i32());
    assert_eq!(r_over, AbiStatus::InvalidArg.as_i32());
    assert_eq!(r_oob, AbiStatus::MemoryFault.as_i32());
    assert_eq!(r_cancel1, AbiStatus::Ok.as_i32());
    assert_eq!(r_cancel2, AbiStatus::NotFound.as_i32());
    assert_eq!(fs.cancel_calls, 1);
    assert_eq!(MAX_IO_BATCH, 32);
    assert_eq!(MAX_IO_IN_FLIGHT, 64);
}

#[test]
fn abi_v1_handle_table_gpu_and_media_ctrl_valid_and_adversarial() {
    let mut table = super::HandleTable::new();
    let f1 = table
        .insert_file(
            FileHandle {
                id: 1,
                generation: 1,
            },
            FileRights::Read,
        )
        .unwrap();
    let g1 = table
        .insert_gpu(GpuHandle(5), [GpuHandle(0); 3], false)
        .unwrap();
    let ro = table
        .insert_gpu(GpuHandle(901), [GpuHandle(0); 3], true)
        .unwrap();
    assert!(f1 > 0 && g1 == 5 && ro == 901);
    assert!(table.contains(f1));
    assert!(table.get_file(g1).is_none()); // no cruce de dominios
    assert!(table.get_gpu(f1).is_none());

    let guest = compile(&format!(
        r#"(module
            (import "{ABI_V1_MODULE}" "io_submit" (func $io_submit (param i32 i32) (result i32)))
            (import "{ABI_V1_MODULE}" "io_poll" (func $io_poll (param i32 i32) (result i32)))
            (import "{ABI_V1_MODULE}" "handle_close" (func $handle_close (param i64) (result i32)))
            (import "{ABI_V1_MODULE}" "gpu_caps" (func $gpu_caps (param i32 i32) (result i32)))
            (import "{ABI_V1_MODULE}" "gpu_create" (func $gpu_create (param i32 i32 i32) (result i64)))
            (import "{ABI_V1_MODULE}" "gpu_write" (func $gpu_write (param i64 i64 i32 i32 i32 i32) (result i32)))
            (import "{ABI_V1_MODULE}" "gpu_copy" (func $gpu_copy (param i64 i64 i32 i32) (result i32)))
            (import "{ABI_V1_MODULE}" "gpu_submit" (func $gpu_submit (param i32 i32 i32) (result i64)))
            (import "{ABI_V1_MODULE}" "media_ctrl" (func $media_ctrl (param i64 i32 i64 i32 i32) (result i32)))
            (memory (export "memory") 1)
            (func (export "wasos_init") (param i32 i32))
            (func (export "wasos_frame") (param i32)
                (local $b1 i64)
                (local $b2 i64)
                (local $mh i64)
                ;; gpu_caps (BYTES = 136, así que 256 debe devolver 136)
                (i32.store (i32.const 16000) (call $gpu_caps (i32.const 16100) (i32.const 256)))
                ;; gpu_create invalid kind -> InvalidArg
                (i64.store (i32.const 16008) (call $gpu_create (i32.const 99) (i32.const 0) (i32.const 0)))
                ;; gpu_create two buffers (desc at 2000)
                (local.set $b1 (call $gpu_create (i32.const {kind_buf}) (i32.const 2000) (i32.const 8)))
                (local.set $b2 (call $gpu_create (i32.const {kind_buf}) (i32.const 2000) (i32.const 8)))
                ;; gpu_write & gpu_copy (copy desc at 2100)
                (i32.store (i32.const 16016) (call $gpu_write (local.get $b1) (i64.const 0) (i32.const 2200) (i32.const 16) (i32.const 0) (i32.const 0)))
                (i32.store (i32.const 16020) (call $gpu_copy (local.get $b1) (local.get $b2) (i32.const 2100) (i32.const 12)))
                ;; gpu_submit tracked
                (i64.store (i32.const 16024) (call $gpu_submit (i32.const 2300) (i32.const 4) (i32.const 1)))
                ;; open media via io_submit (SQ at 4096)
                (drop (call $io_submit (i32.const 4096) (i32.const 1)))
                (drop (call $io_poll (i32.const 8192) (i32.const 1)))
                (local.set $mh (i64.load (i32.const 8208)))
                ;; media_ctrl Info / SetPaused / SetVolume / VideoPlanes
                (i32.store (i32.const 16032) (call $media_ctrl (local.get $mh) (i32.const {m_info}) (i64.const 0) (i32.const 17000) (i32.const 64)))
                (i32.store (i32.const 16036) (call $media_ctrl (local.get $mh) (i32.const {m_pause}) (i64.const 1) (i32.const 0) (i32.const 0)))
                (i32.store (i32.const 16040) (call $media_ctrl (local.get $mh) (i32.const {m_vol}) (i64.const 75) (i32.const 0) (i32.const 0)))
                (i32.store (i32.const 16044) (call $media_ctrl (local.get $mh) (i32.const {m_planes}) (i64.const 0) (i32.const 17100) (i32.const 64)))
                ;; Intentar cerrar plano readonly 901 -> PermissionDenied
                (i32.store (i32.const 16048) (call $handle_close (i64.const 901)))
                ;; Intentar escribir en plano readonly 901 -> PermissionDenied
                (i32.store (i32.const 16052) (call $gpu_write (i64.const 901) (i64.const 0) (i32.const 2200) (i32.const 4) (i32.const 0) (i32.const 0)))
                ;; Cerrar handles válidos y repetir (double close -> NotFound)
                (i32.store (i32.const 16056) (call $handle_close (local.get $b1)))
                (i32.store (i32.const 16060) (call $handle_close (local.get $b1)))
                (i32.store (i32.const 16064) (call $handle_close (local.get $mh)))
                (i32.store (i32.const 16068) (call $handle_close (i64.const 0)))
            )
        )"#,
        kind_buf = GpuCreateKind::Buffer as i32,
        m_info = MediaCtrlOp::Info as i32,
        m_pause = MediaCtrlOp::SetPaused as i32,
        m_vol = MediaCtrlOp::SetVolume as i32,
        m_planes = MediaCtrlOp::VideoPlanes as i32,
    ));

    let limits = AbiLimits::default();
    let validated = ValidatedAbiModule::parse_with_limits(&guest, &limits).unwrap();
    let engine = AbiInstance::build_engine(&limits).unwrap();
    let ticker = EpochTicker::new().unwrap();
    let (module, _, _) =
        AbiInstance::compile_or_deserialize_module(&engine, &validated, None, false).unwrap();
    let mut gpu = FakeGpu::default();
    let mut media = FakeMedia::default();
    let mut inst = AbiInstance::instantiate_module_with_threads(
        SessionId(1),
        &engine,
        &module,
        false,
        limits,
        64,
        64,
        Some(&mut gpu),
        None,
        None,
        None,
        None,
        None,
        None,
        Some(&mut media),
        None,
        &ticker,
        None,
    )
    .unwrap();

    let mem = inst.memory.unwrap();
    // Buffer desc: [usage: Uniform=1, size: 64]
    let mut bdesc = [0u8; 8];
    bdesc[0..4].copy_from_slice(&(GpuBufferUsage::Uniform as u32).to_le_bytes());
    bdesc[4..8].copy_from_slice(&64u32.to_le_bytes());
    mem.write(&mut inst.store, 2000, &bdesc).unwrap();
    // Copy desc: [src_off=0, dst_off=0, len=16]
    let mut cdesc = [0u8; 12];
    cdesc[8..12].copy_from_slice(&16u32.to_le_bytes());
    mem.write(&mut inst.store, 2100, &cdesc).unwrap();
    // Valid GPU batch header version byte at 2300.
    mem.write(
        &mut inst.store,
        2300,
        &[wasos_protocol::GPU_BATCH_VERSION, 0, 0, 0],
    )
    .unwrap();
    // SQ MediaOpenFile with raw handle 5
    let sq_media = SqEntry {
        req_id: 7,
        op: IoOp::MediaOpenFile.as_u16(),
        flags: 0,
        reserved: 0,
        handle: 5,
        offset: 0,
        arg0: 0,
        arg1: 0,
        ptr: 0,
        len: 0,
        out_ptr: 0,
        out_cap: 0,
    };
    mem.write(&mut inst.store, 4096, &sq_media.to_le_bytes())
        .unwrap();

    inst.step_frame_with_storage(
        16,
        100,
        vec![],
        Some(&mut gpu),
        None,
        None,
        None,
        None,
        None,
        None,
        Some(&mut media),
        None,
    )
    .unwrap();

    let read_i32 = |off| {
        let mut b = [0u8; 4];
        mem.read(&inst.store, off, &mut b).unwrap();
        i32::from_le_bytes(b)
    };
    let read_i64 = |off| {
        let mut b = [0u8; 8];
        mem.read(&inst.store, off, &mut b).unwrap();
        i64::from_le_bytes(b)
    };

    assert!(read_i32(16000) > 0);
    assert_eq!(read_i64(16008), AbiStatus::InvalidArg.as_i32() as i64);
    assert_eq!(read_i32(16016), AbiStatus::Ok.as_i32());
    assert_eq!(read_i32(16020), AbiStatus::Ok.as_i32());
    assert_eq!(read_i64(16024), 42);
    assert!(read_i32(16032) > 0);
    assert_eq!(read_i32(16036), AbiStatus::Ok.as_i32());
    assert_eq!(read_i32(16040), AbiStatus::Ok.as_i32());
    assert_eq!(read_i32(16044), 1);
    assert_eq!(read_i32(16048), AbiStatus::PermissionDenied.as_i32());
    assert_eq!(read_i32(16052), AbiStatus::PermissionDenied.as_i32());
    assert_eq!(read_i32(16056), AbiStatus::Ok.as_i32());
    assert_eq!(read_i32(16060), AbiStatus::NotFound.as_i32());
    assert_eq!(read_i32(16064), AbiStatus::Ok.as_i32());
    assert_eq!(read_i32(16068), AbiStatus::InvalidArg.as_i32());
    assert!(media.paused);
    assert_eq!(media.volume, 75);
    assert_eq!(media.closed, vec![11]);
    assert_eq!(gpu.writes, 1);
    assert_eq!(gpu.copies, 1);
    assert_eq!(gpu.submits, 1);
    assert_eq!(gpu.destroyed, vec![GpuHandle(1)]);
}
