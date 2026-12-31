use super::*;

/// Bucle principal del proceso auxiliar `--gpu-child`.
pub fn run_gpu_child_stdio() -> ExitCode {
    // Limita el pool de hilos de llvmpipe (Mesa CPU) en máquinas con muchos núcleos
    // si el operador no fijó LP_NUM_THREADS. Las GPU físicas ignoran esta variable.
    if std::env::var_os("LP_NUM_THREADS").is_none() {
        let cores = std::thread::available_parallelism()
            .map(std::num::NonZeroUsize::get)
            .unwrap_or(2);
        let cap = cores.clamp(1, 4);
        // SAFETY: `run_gpu_child_stdio` es monohilo al entrar, antes de inicializar
        // Vulkan/Mesa o lanzar hilos auxiliares.
        unsafe {
            std::env::set_var("LP_NUM_THREADS", cap.to_string());
        }
    }
    #[cfg(target_os = "linux")]
    let mut shm_child = shm::GpuShmChild::adopt_from_fd3();
    #[cfg(target_os = "linux")]
    let upload_shm_child = shm::GpuShmUploadChild::adopt_from_fd4();
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        let conf =
            crate::sandbox::harden_gpu_child(shm_child.is_some(), upload_shm_child.is_some());
        if !conf.is_strictly_confined() {
            return ExitCode::FAILURE;
        }
    }
    #[cfg(all(target_os = "linux", not(target_arch = "x86_64")))]
    let _ = crate::sandbox::harden_gpu_child(shm_child.is_some(), upload_shm_child.is_some());
    #[cfg(not(target_os = "linux"))]
    let _ = crate::sandbox::harden_gpu_child(false, false);
    let stdin_fd = libc::STDIN_FILENO;
    let stdout_fd = libc::STDOUT_FILENO;
    let mut service: Option<GpuService> = None;

    loop {
        let mut header = [0u8; IPC_HEADER_LEN];
        match read_exact_blocking(stdin_fd, &mut header) {
            Ok(true) => {}
            Ok(false) => return ExitCode::SUCCESS,
            Err(_) => return ExitCode::FAILURE,
        }
        let ver = u16::from_le_bytes([header[0], header[1]]);
        let op = u16::from_le_bytes([header[2], header[3]]);
        let corr = u64::from_le_bytes([
            header[4], header[5], header[6], header[7], header[8], header[9], header[10],
            header[11],
        ]);
        let len = u32::from_le_bytes([header[12], header[13], header[14], header[15]]) as usize;

        if ver != IPC_VERSION
            || corr == 0
            || len > IPC_MAX_PAYLOAD
            || (op == OP_SUBMIT_COMMANDS
                && !(12..=8 + wasos_protocol::GPU_MAX_CMD_BYTES).contains(&len))
        {
            return ExitCode::FAILURE;
        }
        // Los lotes pequeños caben en la pila. Para los grandes, validar la
        // sesión del prefijo antes de reservar el resto del mensaje.
        let mut prefix = [0u8; 1024];
        let mut storage;
        let payload: &[u8] = if op == OP_SUBMIT_COMMANDS {
            let n = len.min(prefix.len());
            if read_exact_blocking(stdin_fd, &mut prefix[..n]).ok() != Some(true) {
                return ExitCode::FAILURE;
            }
            let Some(svc) = service.as_ref() else {
                return ExitCode::FAILURE;
            };
            let session = SessionId(u64::from_le_bytes(prefix[..8].try_into().unwrap()));
            if len - 8 > svc.session_limits(session).max_cmd_bytes {
                return ExitCode::FAILURE;
            }
            if len == n {
                &prefix[..n]
            } else {
                storage = vec![0u8; len];
                storage[..n].copy_from_slice(&prefix[..n]);
                if read_exact_blocking(stdin_fd, &mut storage[n..]).ok() != Some(true) {
                    return ExitCode::FAILURE;
                }
                &storage
            }
        } else {
            storage = vec![0u8; len];
            if len > 0 && read_exact_blocking(stdin_fd, &mut storage).ok() != Some(true) {
                return ExitCode::FAILURE;
            }
            &storage
        };

        if op == OP_SHUTDOWN {
            if let Some(svc) = service.as_mut() {
                svc.clear_all();
            }
            let _ = write_reply(stdout_fd, OP_REPLY_OK, corr, &[]);
            return ExitCode::SUCCESS;
        }

        let mut pending_dmabuf_fd: Option<std::os::unix::io::OwnedFd> = None;
        let result: Result<Vec<u8>, GpuError> = match op {
            OP_INIT => match decode_init_payload(payload) {
                Ok((limits, budget)) => {
                    GpuService::with_limits_and_budget(limits, budget).map(|svc| {
                        service = Some(svc);
                        Vec::new()
                    })
                }
                Err(err) => Err(err),
            },
            OP_RENDER_DMABUF => match service.as_mut() {
                #[cfg(target_os = "linux")]
                Some(svc) => {
                    if payload.len() != 16 {
                        Err(GpuError::InvalidArgument)
                    } else {
                        match (
                            read_u64(payload, 0),
                            read_u32(payload, 8),
                            read_u32(payload, 12),
                        ) {
                            (Ok(s), Ok(w), Ok(h)) => svc
                                .render_session_dmabuf(SessionId(s), w, h)
                                .map(|(maybe_fd, generation, desc)| {
                                    let has_fd = u8::from(maybe_fd.is_some());
                                    pending_dmabuf_fd = maybe_fd;
                                    let mut out = Vec::with_capacity(45);
                                    out.push(has_fd);
                                    out.extend_from_slice(&generation.to_le_bytes());
                                    out.extend_from_slice(&desc.width.to_le_bytes());
                                    out.extend_from_slice(&desc.height.to_le_bytes());
                                    out.extend_from_slice(&desc.stride.to_le_bytes());
                                    out.extend_from_slice(&desc.offset.to_le_bytes());
                                    out.extend_from_slice(&desc.drm_fourcc.to_le_bytes());
                                    out.extend_from_slice(&desc.modifier.to_le_bytes());
                                    out.extend_from_slice(&desc.drm_vendor_id.to_le_bytes());
                                    out.extend_from_slice(&desc.drm_device_id.to_le_bytes());
                                    out
                                }),
                            _ => Err(GpuError::InvalidArgument),
                        }
                    }
                }
                #[cfg(not(target_os = "linux"))]
                Some(_) => Err(GpuError::DeviceUnavailable),
                None => Err(GpuError::DeviceUnavailable),
            },
            _ => match service.as_mut() {
                #[cfg(target_os = "linux")]
                Some(svc) => handle_child_op(
                    svc,
                    op,
                    payload,
                    shm_child.as_mut(),
                    upload_shm_child.as_ref(),
                ),
                #[cfg(not(target_os = "linux"))]
                Some(svc) => handle_child_op(svc, op, payload),
                None => Err(GpuError::DeviceUnavailable),
            },
        };

        let write_ok = match result {
            Ok(data) => {
                let mut res = write_reply(stdout_fd, OP_REPLY_OK, corr, &data);
                #[cfg(target_os = "linux")]
                if res.is_ok()
                    && let Some(fd) = pending_dmabuf_fd.take()
                {
                    use std::os::unix::io::AsRawFd;
                    res = send_fd_blocking(stdout_fd, fd.as_raw_fd());
                }
                res
            }
            Err(err) => write_reply(stdout_fd, OP_REPLY_ERR, corr, &[encode_gpu_error(err)]),
        };
        if write_ok.is_err() {
            return ExitCode::FAILURE;
        }
    }
}

fn handle_child_op(
    svc: &mut GpuService,
    op: u16,
    p: &[u8],
    #[cfg(target_os = "linux")] shm_child: Option<&mut shm::GpuShmChild>,
    #[cfg(target_os = "linux")] upload_shm_child: Option<&shm::GpuShmUploadChild>,
) -> Result<Vec<u8>, GpuError> {
    match op {
        OP_CREATE_BUFFER => {
            if p.len() != 20 {
                return Err(GpuError::InvalidArgument);
            }
            let session = SessionId(read_u64(p, 0)?);
            let usage =
                GpuBufferUsage::from_u32(read_u32(p, 8)?).ok_or(GpuError::InvalidArgument)?;
            let size = read_u64(p, 12)? as usize;
            let h = svc.create_buffer(session, usage, size)?;
            Ok(h.0.to_le_bytes().to_vec())
        }
        OP_WRITE_BUFFER => {
            if p.len() < 20 {
                return Err(GpuError::InvalidArgument);
            }
            let session = SessionId(read_u64(p, 0)?);
            let handle = GpuHandle(read_u32(p, 8)?);
            let offset = read_u64(p, 12)? as usize;
            svc.write_buffer(session, handle, offset, &p[20..])?;
            Ok(Vec::new())
        }
        OP_READ_BUFFER => {
            if p.len() != 24 {
                return Err(GpuError::InvalidArgument);
            }
            let session = SessionId(read_u64(p, 0)?);
            let handle = GpuHandle(read_u32(p, 8)?);
            let offset = read_u64(p, 12)? as usize;
            let len = read_u32(p, 20)? as usize;
            if len > wasos_protocol::GPU_MAX_READBACK_BYTES {
                return Err(GpuError::QuotaExceeded);
            }
            svc.read_buffer(session, handle, offset, len)
        }
        OP_CREATE_TEXTURE => {
            if p.len() != 20 {
                return Err(GpuError::InvalidArgument);
            }
            let session = SessionId(read_u64(p, 0)?);
            let width = read_u32(p, 8)?;
            let height = read_u32(p, 12)?;
            let format =
                GpuTextureFormat::from_u32(read_u32(p, 16)?).ok_or(GpuError::InvalidArgument)?;
            let h = svc.create_texture(
                session,
                GpuTextureDesc {
                    width,
                    height,
                    format,
                },
            )?;
            Ok(h.0.to_le_bytes().to_vec())
        }
        OP_WRITE_TEXTURE => {
            if p.len() < 16 {
                return Err(GpuError::InvalidArgument);
            }
            let session = SessionId(read_u64(p, 0)?);
            let handle = GpuHandle(read_u32(p, 8)?);
            let bytes_per_row = read_u32(p, 12)?;
            svc.write_texture(session, handle, bytes_per_row, &p[16..])?;
            Ok(Vec::new())
        }
        #[cfg(target_os = "linux")]
        OP_WRITE_TEXTURE_SHM => {
            if p.len() != 20 {
                return Err(GpuError::InvalidArgument);
            }
            let session = SessionId(read_u64(p, 0)?);
            let handle = GpuHandle(read_u32(p, 8)?);
            let bytes_per_row = read_u32(p, 12)?;
            let data_len = read_u32(p, 16)? as usize;
            let upload = upload_shm_child.ok_or(GpuError::DeviceUnavailable)?;
            let slice = upload.slice(data_len)?;
            svc.write_texture(session, handle, bytes_per_row, slice)?;
            Ok(Vec::new())
        }
        OP_WRITE_TEXTURE_REGION => {
            if p.len() < 32 {
                return Err(GpuError::InvalidArgument);
            }
            let session = SessionId(read_u64(p, 0)?);
            let handle = GpuHandle(read_u32(p, 8)?);
            let region = wasos_protocol::GpuTextureRegion {
                x: read_u32(p, 12)?,
                y: read_u32(p, 16)?,
                width: read_u32(p, 20)?,
                height: read_u32(p, 24)?,
            };
            let bytes_per_row = read_u32(p, 28)?;
            svc.write_texture_region(session, handle, region, bytes_per_row, &p[32..])?;
            Ok(Vec::new())
        }
        #[cfg(target_os = "linux")]
        OP_WRITE_TEXTURE_REGION_SHM => {
            if p.len() != 36 {
                return Err(GpuError::InvalidArgument);
            }
            let session = SessionId(read_u64(p, 0)?);
            let handle = GpuHandle(read_u32(p, 8)?);
            let region = wasos_protocol::GpuTextureRegion {
                x: read_u32(p, 12)?,
                y: read_u32(p, 16)?,
                width: read_u32(p, 20)?,
                height: read_u32(p, 24)?,
            };
            let bytes_per_row = read_u32(p, 28)?;
            let data_len = read_u32(p, 32)? as usize;
            let upload = upload_shm_child.ok_or(GpuError::DeviceUnavailable)?;
            let slice = upload.slice(data_len)?;
            svc.write_texture_region(session, handle, region, bytes_per_row, slice)?;
            Ok(Vec::new())
        }
        OP_COPY_BUFFER => {
            if p.len() != 40 {
                return Err(GpuError::InvalidArgument);
            }
            let session = SessionId(read_u64(p, 0)?);
            let src = GpuHandle(read_u32(p, 8)?);
            let src_offset = read_u64(p, 12)? as usize;
            let dst = GpuHandle(read_u32(p, 20)?);
            let dst_offset = read_u64(p, 24)? as usize;
            let len = read_u64(p, 32)? as usize;
            svc.copy_buffer(session, src, src_offset, dst, dst_offset, len)?;
            Ok(Vec::new())
        }
        OP_COPY_TEXTURE => {
            if p.len() != 40 {
                return Err(GpuError::InvalidArgument);
            }
            let session = SessionId(read_u64(p, 0)?);
            let src = GpuHandle(read_u32(p, 8)?);
            let dst = GpuHandle(read_u32(p, 12)?);
            let copy = wasos_protocol::GpuTextureCopy {
                src_x: read_u32(p, 16)?,
                src_y: read_u32(p, 20)?,
                dst_x: read_u32(p, 24)?,
                dst_y: read_u32(p, 28)?,
                width: read_u32(p, 32)?,
                height: read_u32(p, 36)?,
            };
            svc.copy_texture(session, src, dst, copy)?;
            Ok(Vec::new())
        }
        OP_CREATE_TEXTURE_PIPELINE => {
            if p.len() < 24 {
                return Err(GpuError::InvalidArgument);
            }
            let session = SessionId(read_u64(p, 0)?);
            let desc = decode_pipeline_desc(&p[8..20])?;
            let count = read_u32(p, 20)? as usize;
            if count > 3 || p.len() != 24 + count * 4 {
                return Err(GpuError::InvalidArgument);
            }
            let mut planes = Vec::with_capacity(count);
            for i in 0..count {
                planes.push(GpuHandle(read_u32(p, 24 + i * 4)?));
            }
            let h = svc.create_texture_pipeline(session, desc, &planes)?;
            Ok(h.0.to_le_bytes().to_vec())
        }
        OP_CREATE_RENDER_TARGET => {
            if p.len() != 20 {
                return Err(GpuError::InvalidArgument);
            }
            let session = SessionId(read_u64(p, 0)?);
            let width = read_u32(p, 8)?;
            let height = read_u32(p, 12)?;
            let format =
                GpuTextureFormat::from_u32(read_u32(p, 16)?).ok_or(GpuError::InvalidArgument)?;
            let h = svc.create_render_target(
                session,
                GpuTextureDesc {
                    width,
                    height,
                    format,
                },
            )?;
            Ok(h.0.to_le_bytes().to_vec())
        }
        OP_CREATE_BIND_GROUP => {
            if p.len() < 12 {
                return Err(GpuError::InvalidArgument);
            }
            let session = SessionId(read_u64(p, 0)?);
            let count = read_u32(p, 8)? as usize;
            if count == 0 || count > GPU_MAX_BIND_GROUP_ENTRIES || p.len() != 12 + count * 12 {
                return Err(GpuError::InvalidArgument);
            }
            let mut entries = Vec::with_capacity(count);
            for i in 0..count {
                let base = 12 + i * 12;
                let binding = read_u32(p, base)?;
                let kind = GpuBindEntryKind::from_u32(read_u32(p, base + 4)?)
                    .ok_or(GpuError::InvalidArgument)?;
                let handle = GpuHandle(read_u32(p, base + 8)?);
                entries.push(GpuBindGroupEntry {
                    binding,
                    kind,
                    handle,
                });
            }
            let h = svc.create_bind_group(session, &entries)?;
            Ok(h.0.to_le_bytes().to_vec())
        }
        OP_CREATE_BIND_GROUP_PIPELINE => {
            if p.len() < 24 {
                return Err(GpuError::InvalidArgument);
            }
            let session = SessionId(read_u64(p, 0)?);
            let desc = decode_pipeline_desc(&p[8..20])?;
            let count = read_u32(p, 20)? as usize;
            if count > GPU_MAX_BIND_GROUPS_PER_PIPELINE || p.len() != 24 + count * 4 {
                return Err(GpuError::InvalidArgument);
            }
            let mut bgs = Vec::with_capacity(count);
            for i in 0..count {
                bgs.push(GpuHandle(read_u32(p, 24 + i * 4)?));
            }
            let h = svc.create_bind_group_pipeline(session, desc, &bgs)?;
            Ok(h.0.to_le_bytes().to_vec())
        }
        OP_CREATE_COMPUTE_PIPELINE => {
            if p.len() < 20 {
                return Err(GpuError::InvalidArgument);
            }
            let session = SessionId(read_u64(p, 0)?);
            let shader = GpuHandle(read_u32(p, 8)?);
            let entry_len = read_u32(p, 12)? as usize;
            if entry_len > GPU_MAX_COMPUTE_ENTRY_BYTES || p.len() < 16 + entry_len + 4 {
                return Err(GpuError::InvalidArgument);
            }
            let entry = std::str::from_utf8(&p[16..16 + entry_len])
                .map_err(|_| GpuError::InvalidArgument)?;
            let bg_count_off = 16 + entry_len;
            let count = read_u32(p, bg_count_off)? as usize;
            if count > GPU_MAX_BIND_GROUPS_PER_PIPELINE || p.len() != bg_count_off + 4 + count * 4 {
                return Err(GpuError::InvalidArgument);
            }
            let mut bgs = Vec::with_capacity(count);
            for i in 0..count {
                bgs.push(GpuHandle(read_u32(p, bg_count_off + 4 + i * 4)?));
            }
            let h = svc.create_compute_pipeline(session, shader, entry, &bgs)?;
            Ok(h.0.to_le_bytes().to_vec())
        }
        OP_CREATE_SHADER => {
            if p.len() < 8 {
                return Err(GpuError::InvalidArgument);
            }
            let session = SessionId(read_u64(p, 0)?);
            let wgsl = std::str::from_utf8(&p[8..]).map_err(|_| GpuError::ShaderInvalid)?;
            let h = svc.create_shader(session, wgsl)?;
            Ok(h.0.to_le_bytes().to_vec())
        }
        OP_CREATE_PIPELINE => {
            if p.len() != 20 {
                return Err(GpuError::InvalidArgument);
            }
            let session = SessionId(read_u64(p, 0)?);
            let desc = decode_pipeline_desc(&p[8..20])?;
            let h = svc.create_pipeline(session, desc)?;
            Ok(h.0.to_le_bytes().to_vec())
        }
        OP_SUBMIT_COMMANDS => {
            if p.len() < 8 {
                return Err(GpuError::InvalidArgument);
            }
            let session = SessionId(read_u64(p, 0)?);
            let ticket = svc.submit_commands_tracked(session, &p[8..])?;
            Ok(ticket.0.to_le_bytes().to_vec())
        }
        OP_QUERY_CAPS => {
            if !p.is_empty() {
                return Err(GpuError::InvalidArgument);
            }
            let mut out = Vec::with_capacity(1 + wasos_protocol::GpuDeviceCaps::BYTES + 8);
            if svc.host_vulkan_initialized() {
                out.push(1);
                out.extend_from_slice(&svc.device_caps().encode());
                out.extend_from_slice(&svc.physical_vram_bytes().to_le_bytes());
            } else {
                out.push(0);
            }
            Ok(out)
        }
        OP_POLL_TICKET => {
            if p.len() != 16 {
                return Err(GpuError::InvalidArgument);
            }
            let session = SessionId(read_u64(p, 0)?);
            let ticket = wasos_protocol::GpuTicket(read_u64(p, 8)?);
            let status = svc.poll_ticket(session, ticket)?;
            Ok(vec![status as u8])
        }
        OP_READ_START => {
            if p.len() != 24 {
                return Err(GpuError::InvalidArgument);
            }
            let session = SessionId(read_u64(p, 0)?);
            let handle = GpuHandle(read_u32(p, 8)?);
            let offset = read_u64(p, 12)? as usize;
            let len = read_u32(p, 20)? as usize;
            let read_id = svc.read_buffer_start(session, handle, offset, len)?;
            Ok(read_id.0.to_le_bytes().to_vec())
        }
        OP_READ_TEXTURE_START => {
            if p.len() != 28 {
                return Err(GpuError::InvalidArgument);
            }
            let session = SessionId(read_u64(p, 0)?);
            let handle = GpuHandle(read_u32(p, 8)?);
            let region = wasos_protocol::GpuTextureRegion {
                x: read_u32(p, 12)?,
                y: read_u32(p, 16)?,
                width: read_u32(p, 20)?,
                height: read_u32(p, 24)?,
            };
            let read_id = svc.read_texture_start(session, handle, region)?;
            Ok(read_id.0.to_le_bytes().to_vec())
        }
        OP_READ_POLL => {
            if p.len() != 16 {
                return Err(GpuError::InvalidArgument);
            }
            let session = SessionId(read_u64(p, 0)?);
            let read_id = wasos_protocol::GpuReadId(read_u64(p, 8)?);
            let status = svc.read_buffer_poll(session, read_id)?;
            Ok(vec![status as u8])
        }
        OP_READ_TAKE => {
            if p.len() != 20 {
                return Err(GpuError::InvalidArgument);
            }
            let session = SessionId(read_u64(p, 0)?);
            let read_id = wasos_protocol::GpuReadId(read_u64(p, 8)?);
            let max_len = read_u32(p, 16)? as usize;
            svc.read_buffer_take(session, read_id, max_len)
        }
        OP_READ_CANCEL => {
            if p.len() != 16 {
                return Err(GpuError::InvalidArgument);
            }
            let session = SessionId(read_u64(p, 0)?);
            let read_id = wasos_protocol::GpuReadId(read_u64(p, 8)?);
            svc.read_buffer_cancel(session, read_id)?;
            Ok(Vec::new())
        }
        OP_DESTROY_HANDLE => {
            if p.len() != 12 {
                return Err(GpuError::InvalidArgument);
            }
            let session = SessionId(read_u64(p, 0)?);
            let handle = GpuHandle(read_u32(p, 8)?);
            svc.destroy_handle(session, handle)?;
            Ok(Vec::new())
        }
        OP_RENDER_OFFSCREEN => {
            if p.len() != 16 {
                return Err(GpuError::InvalidArgument);
            }
            let session = SessionId(read_u64(p, 0)?);
            let width = read_u32(p, 8)?;
            let height = read_u32(p, 12)?;
            svc.render_session_offscreen(session, width, height)
        }
        OP_RENDER_OFFSCREEN_SHM => {
            #[cfg(target_os = "linux")]
            {
                if p.len() != 16 {
                    return Err(GpuError::InvalidArgument);
                }
                let session = SessionId(read_u64(p, 0)?);
                let width = read_u32(p, 8)?;
                let height = read_u32(p, 12)?;
                let expected = (width as usize)
                    .checked_mul(height as usize)
                    .and_then(|n| n.checked_mul(4))
                    .ok_or(GpuError::InvalidArgument)?;
                let shm = shm_child.ok_or(GpuError::InvalidArgument)?;
                if expected > shm.len() {
                    return Err(GpuError::InvalidArgument);
                }
                svc.render_session_offscreen_into(
                    session,
                    width,
                    height,
                    &mut shm.as_mut_slice()[..expected],
                )?;
                let mut reply = Vec::with_capacity(12);
                reply.extend_from_slice(&width.to_le_bytes());
                reply.extend_from_slice(&height.to_le_bytes());
                reply.extend_from_slice(&(expected as u32).to_le_bytes());
                Ok(reply)
            }
            #[cfg(not(target_os = "linux"))]
            {
                Err(GpuError::InvalidArgument)
            }
        }
        OP_CLOSE_SESSION => {
            if p.len() != 8 {
                return Err(GpuError::InvalidArgument);
            }
            svc.close_session(SessionId(read_u64(p, 0)?));
            Ok(Vec::new())
        }
        OP_SET_SESSION_LIMITS => {
            let (session, limits) = decode_session_limits_payload(p)?;
            svc.set_session_limits(session, limits)?;
            Ok(Vec::new())
        }
        OP_CLEAR_SESSION_LIMITS => {
            if p.len() != 8 {
                return Err(GpuError::InvalidArgument);
            }
            svc.clear_session_limits(SessionId(read_u64(p, 0)?));
            Ok(Vec::new())
        }
        OP_COMPLETE_INFLIGHT => {
            if p.len() != 9 || p[8] > 1 {
                return Err(GpuError::InvalidArgument);
            }
            let session = SessionId(read_u64(p, 0)?);
            if p[8] == 1 {
                svc.invalidate_frame(session);
            }
            svc.complete_session_inflight(session)?;
            Ok(Vec::new())
        }
        OP_CLEAR_ALL => {
            svc.clear_all();
            Ok(Vec::new())
        }
        _ => Err(GpuError::InvalidArgument),
    }
}
