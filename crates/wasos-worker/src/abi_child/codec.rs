use super::MAX_EVENTS_PER_STEP;
use super::io::FrameTransportStats;
use crate::abi_ipc::MAX_ABI_IPC_BYTES;
use crate::abi_shm::{
    ABI_SHM_FORMAT_RGBA8, ChildSharedSlots, ParentSharedSlots, SHARED_FRAME_DESC_BYTES,
    SharedFrameDesc,
};
use std::io;
use wasos_protocol::{
    ABI_EVENT_BYTES, ABI_MAX_NAV_BYTES, AbiError, AbiEvent, AbiFrameReport, AbiLimits,
    AbiNavRequest, NavMode, NetUrl, SessionId, WsUrl,
};

pub(super) fn encode_error(err: AbiError) -> u8 {
    match err {
        AbiError::InvalidLimits => 1,
        AbiError::InvalidEvent => 2,
        AbiError::InvalidModule => 3,
        AbiError::ForbiddenImport => 4,
        AbiError::MissingExport => 5,
        AbiError::MemoryOutOfBounds => 6,
        AbiError::OutOfFuel => 7,
        AbiError::Timeout => 17,
        AbiError::InvalidSurfaceDimensions => 8,
        AbiError::InvalidLog => 9,
        AbiError::InvalidNavTarget => 10,
        AbiError::UserActivationRequired => 11,
        AbiError::InstanceLimitExceeded => 12,
        AbiError::InstanceNotFound => 13,
        AbiError::WrongOwner => 14,
        AbiError::ExecutionFailed => 15,
        AbiError::Exited(_) => 18,
        AbiError::Unavailable => 16,
    }
}

pub(super) fn encode_error_payload(err: AbiError) -> Vec<u8> {
    match err {
        AbiError::Exited(code) => {
            let b = code.to_le_bytes();
            vec![18, b[0], b[1], b[2], b[3]]
        }
        other => vec![encode_error(other)],
    }
}

pub(super) fn decode_error_payload(payload: &[u8]) -> Result<AbiError, io::Error> {
    match payload {
        [18, b0, b1, b2, b3] => Ok(AbiError::Exited(i32::from_le_bytes([*b0, *b1, *b2, *b3]))),
        [code] => decode_error(*code),
        _ => Err(invalid_data("payload de error ABI inválido")),
    }
}

pub(super) fn decode_error(code: u8) -> Result<AbiError, io::Error> {
    match code {
        1 => Ok(AbiError::InvalidLimits),
        2 => Ok(AbiError::InvalidEvent),
        3 => Ok(AbiError::InvalidModule),
        4 => Ok(AbiError::ForbiddenImport),
        5 => Ok(AbiError::MissingExport),
        6 => Ok(AbiError::MemoryOutOfBounds),
        7 => Ok(AbiError::OutOfFuel),
        17 => Ok(AbiError::Timeout),
        8 => Ok(AbiError::InvalidSurfaceDimensions),
        9 => Ok(AbiError::InvalidLog),
        10 => Ok(AbiError::InvalidNavTarget),
        11 => Ok(AbiError::UserActivationRequired),
        12 => Ok(AbiError::InstanceLimitExceeded),
        13 => Ok(AbiError::InstanceNotFound),
        14 => Ok(AbiError::WrongOwner),
        15 => Ok(AbiError::ExecutionFailed),
        18 => Ok(AbiError::Exited(0)),
        16 => Ok(AbiError::Unavailable),
        _ => Err(invalid_data("código de error ABI desconocido")),
    }
}

pub(super) fn invalid_data(msg: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}

struct Cursor<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    fn take(&mut self, len: usize) -> io::Result<&'a [u8]> {
        let end = self
            .pos
            .checked_add(len)
            .ok_or_else(|| invalid_data("desbordamiento de cursor IPC"))?;
        if end > self.buf.len() {
            return Err(invalid_data("trama IPC truncada"));
        }
        let slice = &self.buf[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn read_u8(&mut self) -> io::Result<u8> {
        Ok(self.take(1)?[0])
    }

    fn read_u32(&mut self) -> io::Result<u32> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn read_u64(&mut self) -> io::Result<u64> {
        let b = self.take(8)?;
        Ok(u64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    fn read_bytes(&mut self, max_len: usize) -> io::Result<&'a [u8]> {
        let len = self.read_u32()? as usize;
        if len > max_len {
            return Err(invalid_data("campo IPC excede cuota"));
        }
        self.take(len)
    }

    fn finish(&self) -> io::Result<()> {
        if self.pos == self.buf.len() {
            Ok(())
        } else {
            Err(invalid_data("bytes sobrantes en trama IPC"))
        }
    }
}

fn push_bytes(out: &mut Vec<u8>, bytes: &[u8]) -> io::Result<()> {
    let len = u32::try_from(bytes.len()).map_err(|_| invalid_data("campo IPC > u32"))?;
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(bytes);
    Ok(())
}

const SPAWN_AOT_FLAG_CAPTURE: u8 = 0x01;
const SPAWN_AOT_FLAG_PRECOMPILED: u8 = 0x02;
const SPAWN_FLAG_WASI_LITE: u8 = 0x04;

#[allow(clippy::too_many_arguments)]
pub(super) fn encode_spawn(
    profile: wasos_protocol::GpuProfile,
    owner: SessionId,
    width: u32,
    height: u32,
    limits: AbiLimits,
    wasm: &[u8],
    precompiled: Option<&[u8]>,
    capture_aot: bool,
) -> io::Result<Vec<u8>> {
    if wasm.len() > limits.max_module_bytes || wasm.len() > wasos_protocol::ABI_MAX_MODULE_BYTES {
        return Err(invalid_data("módulo Wasm excede límite"));
    }
    let pre_len = precompiled.map_or(0, <[u8]>::len);
    if pre_len > wasos_protocol::ABI_MAX_AOT_ARTIFACT_BYTES {
        return Err(invalid_data("artefacto AOT excede límite"));
    }
    let mut flags = 0u8;
    if capture_aot {
        flags |= SPAWN_AOT_FLAG_CAPTURE;
    }
    if precompiled.is_some() {
        flags |= SPAWN_AOT_FLAG_PRECOMPILED;
    }
    if limits.wasi_lite_enabled() {
        flags |= SPAWN_FLAG_WASI_LITE;
    }
    let mut out = Vec::with_capacity(
        117 + wasm.len()
            + if precompiled.is_some() {
                4 + pre_len
            } else {
                0
            },
    );
    out.extend_from_slice(&owner.0.to_le_bytes());
    out.extend_from_slice(&width.to_le_bytes());
    out.extend_from_slice(&height.to_le_bytes());
    out.extend_from_slice(&(limits.max_instances as u32).to_le_bytes());
    out.extend_from_slice(&(limits.max_memory_bytes as u64).to_le_bytes());
    out.extend_from_slice(&(limits.max_module_bytes as u64).to_le_bytes());
    out.extend_from_slice(&limits.max_fuel_per_init.to_le_bytes());
    out.extend_from_slice(&limits.max_fuel_per_frame.to_le_bytes());
    out.extend_from_slice(&limits.max_init_ms.to_le_bytes());
    out.extend_from_slice(&limits.max_frame_ms.to_le_bytes());
    out.extend_from_slice(&limits.max_surface_width.to_le_bytes());
    out.extend_from_slice(&limits.max_surface_height.to_le_bytes());
    out.extend_from_slice(&(limits.max_log_bytes as u32).to_le_bytes());
    out.extend_from_slice(&(limits.max_logs_per_frame as u32).to_le_bytes());
    out.extend_from_slice(&limits.max_guest_threads.to_le_bytes());
    out.extend_from_slice(&profile.encode());
    push_bytes(&mut out, wasm)?;
    out.push(flags);
    if let Some(cwasm) = precompiled {
        push_bytes(&mut out, cwasm)?;
    }
    Ok(out)
}

#[allow(clippy::type_complexity)]
pub(super) fn decode_spawn(
    payload: &[u8],
) -> io::Result<(
    SessionId,
    u32,
    u32,
    AbiLimits,
    wasos_protocol::GpuProfile,
    Vec<u8>,
    Option<Vec<u8>>,
    bool,
)> {
    let mut c = Cursor::new(payload);
    let owner = SessionId(c.read_u64()?);
    let width = c.read_u32()?;
    let height = c.read_u32()?;
    let max_instances = c.read_u32()? as usize;
    let max_memory_bytes =
        usize::try_from(c.read_u64()?).map_err(|_| invalid_data("max_memory_bytes inválido"))?;
    let max_module_bytes =
        usize::try_from(c.read_u64()?).map_err(|_| invalid_data("max_module_bytes inválido"))?;
    let max_fuel_per_init = c.read_u64()?;
    let max_fuel_per_frame = c.read_u64()?;
    let max_init_ms = c.read_u32()?;
    let max_frame_ms = c.read_u32()?;
    let max_surface_width = c.read_u32()?;
    let max_surface_height = c.read_u32()?;
    let max_log_bytes = c.read_u32()? as usize;
    let max_logs_per_frame = c.read_u32()? as usize;
    let max_guest_threads = c.read_u32()?;
    let profile = wasos_protocol::GpuProfile {
        features: c.read_u32()?,
        buffer_bytes: c.read_u32()?,
        command_bytes: c.read_u32()?,
        draws: c.read_u32()?,
        vertices: c.read_u32()?,
    };
    let wasm = c
        .read_bytes(max_module_bytes.min(wasos_protocol::ABI_MAX_MODULE_BYTES))?
        .to_vec();
    let aot_flags = c.read_u8()?;
    if aot_flags & !(SPAWN_AOT_FLAG_CAPTURE | SPAWN_AOT_FLAG_PRECOMPILED | SPAWN_FLAG_WASI_LITE)
        != 0
    {
        return Err(invalid_data("flags AOT inválidos"));
    }
    let capture_aot = aot_flags & SPAWN_AOT_FLAG_CAPTURE != 0;
    let wasi_lite = aot_flags & SPAWN_FLAG_WASI_LITE != 0;
    let precompiled = if aot_flags & SPAWN_AOT_FLAG_PRECOMPILED != 0 {
        Some(
            c.read_bytes(wasos_protocol::ABI_MAX_AOT_ARTIFACT_BYTES)?
                .to_vec(),
        )
    } else {
        None
    };
    c.finish()?;
    let limits = AbiLimits::new(
        max_instances,
        max_memory_bytes,
        max_fuel_per_init,
        max_fuel_per_frame,
        max_surface_width,
        max_surface_height,
        max_log_bytes,
        max_logs_per_frame,
    )
    .and_then(|l| l.with_max_module_bytes(max_module_bytes))
    .and_then(|l| l.with_timeouts(max_init_ms, max_frame_ms))
    .and_then(|l| l.with_max_guest_threads(max_guest_threads))
    .map(|l| l.with_wasi_lite(wasi_lite))
    .map_err(|_| invalid_data("límites ABI inválidos"))?;
    Ok((
        owner,
        width,
        height,
        limits,
        profile,
        wasm,
        precompiled,
        capture_aot,
    ))
}

pub(super) fn encode_spawn_ok(aot_used: bool, artifact: Option<&[u8]>) -> io::Result<Vec<u8>> {
    let art_len = artifact.map_or(0, <[u8]>::len);
    if art_len > wasos_protocol::ABI_MAX_AOT_ARTIFACT_BYTES {
        return Err(invalid_data("artefacto AOT excede límite"));
    }
    let mut out = Vec::with_capacity(5 + art_len);
    out.push(u8::from(aot_used));
    out.extend_from_slice(&(art_len as u32).to_le_bytes());
    if let Some(bytes) = artifact {
        out.extend_from_slice(bytes);
    }
    Ok(out)
}

pub(super) fn decode_spawn_ok(payload: &[u8]) -> io::Result<(bool, Option<Vec<u8>>)> {
    let mut c = Cursor::new(payload);
    let used_byte = c.read_u8()?;
    let aot_used = match used_byte {
        0 => false,
        1 => true,
        _ => return Err(invalid_data("flag aot_used inválido")),
    };
    let art_len = c.read_u32()? as usize;
    if art_len > wasos_protocol::ABI_MAX_AOT_ARTIFACT_BYTES {
        return Err(invalid_data("artefacto AOT excede límite"));
    }
    let artifact = if art_len > 0 {
        Some(c.take(art_len)?.to_vec())
    } else {
        None
    };
    c.finish()?;
    Ok((aot_used, artifact))
}

#[cfg(test)]
pub(super) fn encode_step(dt_ms: u32, now_ms: u64, events: &[AbiEvent]) -> io::Result<Vec<u8>> {
    encode_step_with_shm(dt_ms, now_ms, events, None)
}

#[cfg(test)]
fn encode_step_with_shm(
    dt_ms: u32,
    now_ms: u64,
    events: &[AbiEvent],
    shm_meta: Option<(u32, u8, u64)>,
) -> io::Result<Vec<u8>> {
    encode_step_with_gamepads_and_shm(
        dt_ms,
        now_ms,
        events,
        [wasos_protocol::GamepadSnapshot::empty(); 4],
        shm_meta,
    )
}

pub(super) fn encode_step_with_gamepads_and_shm(
    dt_ms: u32,
    now_ms: u64,
    events: &[AbiEvent],
    gamepads: [wasos_protocol::GamepadSnapshot; 4],
    shm_meta: Option<(u32, u8, u64)>,
) -> io::Result<Vec<u8>> {
    if events.len() > MAX_EVENTS_PER_STEP {
        return Err(invalid_data("demasiados eventos en un frame"));
    }
    let extra = if shm_meta.is_some() { 13 } else { 0 };
    let mut out = Vec::with_capacity(
        16 + events.len() * ABI_EVENT_BYTES + wasos_protocol::GAMEPAD_TABLE_BYTES + extra,
    );
    out.extend_from_slice(&dt_ms.to_le_bytes());
    out.extend_from_slice(&now_ms.to_le_bytes());
    out.extend_from_slice(&(events.len() as u32).to_le_bytes());
    for ev in events {
        out.extend_from_slice(&ev.encode());
    }
    for snap in gamepads {
        out.extend_from_slice(&snap.encode());
    }
    if let Some((generation, slot, seq)) = shm_meta {
        out.extend_from_slice(&generation.to_le_bytes());
        out.push(slot);
        out.extend_from_slice(&seq.to_le_bytes());
    }
    Ok(out)
}

pub(super) fn decode_step_with_shm(
    payload: &[u8],
) -> io::Result<(
    u32,
    u64,
    Vec<AbiEvent>,
    [wasos_protocol::GamepadSnapshot; 4],
    Option<(u32, u8, u64)>,
)> {
    let mut c = Cursor::new(payload);
    let dt_ms = c.read_u32()?;
    let now_ms = c.read_u64()?;
    let count = c.read_u32()? as usize;
    if count > MAX_EVENTS_PER_STEP {
        return Err(invalid_data("demasiados eventos en trama IPC"));
    }
    let mut events = Vec::with_capacity(count);
    for _ in 0..count {
        let slice = c.take(ABI_EVENT_BYTES)?;
        let raw: &[u8; ABI_EVENT_BYTES] = slice
            .try_into()
            .map_err(|_| invalid_data("evento ABI truncado"))?;
        events.push(AbiEvent::decode(raw).map_err(|_| invalid_data("evento ABI inválido"))?);
    }
    let mut gamepads = [wasos_protocol::GamepadSnapshot::empty(); 4];
    for slot in &mut gamepads {
        let slice = c.take(wasos_protocol::GAMEPAD_STATE_BYTES)?;
        let raw: &[u8; wasos_protocol::GAMEPAD_STATE_BYTES] = slice
            .try_into()
            .map_err(|_| invalid_data("estado gamepad truncado"))?;
        *slot = wasos_protocol::GamepadSnapshot::decode(raw)
            .map_err(|_| invalid_data("estado gamepad inválido"))?;
    }
    let remaining = c.buf.len().saturating_sub(c.pos);
    let shm_meta = if remaining == 0 {
        None
    } else if remaining == 13 {
        let generation = c.read_u32()?;
        let slot = c.read_u8()?;
        let seq = c.read_u64()?;
        if slot > 1 || generation == 0 {
            return Err(invalid_data("metadatos shm de step inválidos"));
        }
        Some((generation, slot, seq))
    } else {
        return Err(invalid_data("bytes sobrantes en trama OP_STEP"));
    };
    c.finish()?;
    Ok((dt_ms, now_ms, events, gamepads, shm_meta))
}

pub(super) fn format_net_url(url: &NetUrl) -> String {
    let scheme = if url.is_plain_loopback() {
        "http"
    } else {
        "https"
    };
    let default_port = if url.is_plain_loopback() { 80 } else { 443 };
    let host = if url.host().contains(':') {
        format!("[{}]", url.host())
    } else {
        url.host().to_owned()
    };
    if url.port() == default_port {
        format!("{scheme}://{host}{}", url.path_and_query())
    } else {
        format!("{scheme}://{host}:{}{}", url.port(), url.path_and_query())
    }
}

pub(super) fn format_ws_url(url: &WsUrl) -> String {
    let scheme = if url.is_plain_loopback() { "ws" } else { "wss" };
    let default_port = if url.is_plain_loopback() { 80 } else { 443 };
    let host = if url.host().contains(':') {
        format!("[{}]", url.host())
    } else {
        url.host().to_owned()
    };
    if url.port() == default_port {
        format!("{scheme}://{host}{}", url.path_and_query())
    } else {
        format!("{scheme}://{host}:{}{}", url.port(), url.path_and_query())
    }
}

pub(super) fn encode_frame_report(report: &AbiFrameReport) -> io::Result<Vec<u8>> {
    encode_frame_report_with_shm(report, None)
}

pub(super) fn encode_frame_report_with_shm(
    report: &AbiFrameReport,
    shm: Option<(&mut ChildSharedSlots, (u32, u8, u64))>,
) -> io::Result<Vec<u8>> {
    let mut out = Vec::with_capacity(64);
    out.extend_from_slice(&(report.events_consumed as u32).to_le_bytes());
    out.push(u8::from(report.gpu_submitted));
    match (&report.presented, shm) {
        (None, _) => out.push(0),
        (Some((w, h, rgba)), Some((slots, (generation, slot, seq)))) => {
            let stride = w
                .checked_mul(4)
                .ok_or_else(|| invalid_data("overflow en stride RGBA"))?;
            slots
                .write_slot(slot as usize, rgba)
                .map_err(|_| invalid_data("frame excede capacidad de slot compartido"))?;
            let desc = SharedFrameDesc {
                slot,
                format: ABI_SHM_FORMAT_RGBA8,
                width: *w,
                height: *h,
                stride,
                offset: 0,
                seq,
                generation,
            };
            out.push(2);
            out.extend_from_slice(&desc.encode());
        }
        (Some((w, h, rgba)), None) => {
            out.push(1);
            out.extend_from_slice(&w.to_le_bytes());
            out.extend_from_slice(&h.to_le_bytes());
            push_bytes(&mut out, rgba)?;
        }
    }
    out.extend_from_slice(&(report.logs.len() as u32).to_le_bytes());
    for log in &report.logs {
        push_bytes(&mut out, log.as_bytes())?;
    }
    match &report.nav_request {
        None => out.push(0),
        Some(AbiNavRequest::SameOrigin { route, mode }) => {
            out.push(1);
            out.push(match mode {
                NavMode::Push => 0,
                NavMode::Replace => 1,
            });
            push_bytes(&mut out, route.as_relative_url().as_bytes())?;
        }
        Some(AbiNavRequest::CrossOrigin { url }) => {
            out.push(2);
            push_bytes(&mut out, format_net_url(url).as_bytes())?;
        }
    }
    out.push(match report.pointer_capture {
        None => 0,
        Some(false) => 1,
        Some(true) => 2,
    });
    out.extend_from_slice(&report.memory_bytes.to_le_bytes());
    if out.len() > MAX_ABI_IPC_BYTES {
        return Err(invalid_data("reporte de frame excede límite IPC"));
    }
    Ok(out)
}

#[cfg(test)]
pub(super) fn decode_frame_report(
    payload: &[u8],
    limits: &AbiLimits,
    max_events: usize,
    on_demand: bool,
) -> io::Result<AbiFrameReport> {
    let mut stats = FrameTransportStats::default();
    decode_frame_report_with_shm(payload, limits, max_events, on_demand, None, &mut stats)
}

pub(super) fn decode_frame_report_with_shm(
    payload: &[u8],
    limits: &AbiLimits,
    max_events: usize,
    on_demand: bool,
    shm: Option<(&ParentSharedSlots, u8, u64, u32)>,
    stats: &mut FrameTransportStats,
) -> io::Result<AbiFrameReport> {
    let mut c = Cursor::new(payload);
    let events_consumed = c.read_u32()? as usize;
    if events_consumed > max_events {
        return Err(invalid_data("events_consumed excede eventos enviados"));
    }
    let gpu_submitted = match c.read_u8()? {
        0 => false,
        1 => true,
        _ => return Err(invalid_data("bandera gpu_submitted inválida")),
    };
    let presented = match c.read_u8()? {
        0 => None,
        1 => {
            if shm.is_some() {
                return Err(invalid_data(
                    "se recibió frame inline cuando el modo activo es SharedMemfd",
                ));
            }
            let w = c.read_u32()?;
            let h = c.read_u32()?;
            let expected = limits
                .validate_surface_bytes(w, h)
                .map_err(|_| invalid_data("dimensiones de superficie inválidas"))?;
            let rgba = c.read_bytes(expected)?;
            if rgba.len() != expected {
                return Err(invalid_data("tamaño RGBA no coincide con dimensiones"));
            }
            stats.inline_frames = stats.inline_frames.saturating_add(1);
            stats.inline_rgba_bytes = stats.inline_rgba_bytes.saturating_add(expected as u64);
            Some((w, h, rgba.to_vec()))
        }
        2 => {
            let Some((slots, expected_slot, expected_seq, expected_gen)) = shm else {
                return Err(invalid_data(
                    "frame compartido inesperado en modo InlinePipe",
                ));
            };
            let raw_desc = c.take(SHARED_FRAME_DESC_BYTES)?;
            let desc = SharedFrameDesc::decode(raw_desc)
                .ok_or_else(|| invalid_data("descriptor compartido truncado"))?;
            let (offset, stride, row_bytes) = desc
                .validate_against(
                    expected_slot,
                    expected_seq,
                    expected_gen,
                    slots.slot_bytes(),
                )
                .map_err(invalid_data)?;
            let expected = limits
                .validate_surface_bytes(desc.width, desc.height)
                .map_err(|_| invalid_data("dimensiones de superficie compartida inválidas"))?;
            let rgba = slots
                .read_frame_copy(
                    desc.slot as usize,
                    offset,
                    desc.height as usize,
                    stride,
                    row_bytes,
                )
                .map_err(|_| invalid_data("fallo leyendo slot compartido"))?;
            if rgba.len() != expected {
                return Err(invalid_data("tamaño RGBA compartido inconsistente"));
            }
            stats.shared_frames = stats.shared_frames.saturating_add(1);
            stats.shared_rgba_bytes = stats.shared_rgba_bytes.saturating_add(expected as u64);
            Some((desc.width, desc.height, rgba))
        }
        _ => return Err(invalid_data("bandera presented inválida")),
    };
    let log_count = c.read_u32()? as usize;
    if log_count > limits.max_logs_per_frame {
        return Err(invalid_data("exceso de logs por frame"));
    }
    let mut logs = Vec::with_capacity(log_count);
    for _ in 0..log_count {
        let raw = c.read_bytes(limits.max_log_bytes)?;
        let text = std::str::from_utf8(raw).map_err(|_| invalid_data("log UTF-8 inválido"))?;
        logs.push(text.to_owned());
    }
    let nav_request = match c.read_u8()? {
        0 => None,
        1 => {
            let mode = match c.read_u8()? {
                0 => NavMode::Push,
                1 => NavMode::Replace,
                _ => return Err(invalid_data("NavMode inválido")),
            };
            let raw = c.read_bytes(ABI_MAX_NAV_BYTES)?;
            let text = std::str::from_utf8(raw).map_err(|_| invalid_data("ruta nav inválida"))?;
            Some(
                AbiNavRequest::parse(text, mode)
                    .map_err(|_| invalid_data("solicitud nav same-origin inválida"))?,
            )
        }
        2 => {
            let raw = c.read_bytes(ABI_MAX_NAV_BYTES)?;
            let text = std::str::from_utf8(raw).map_err(|_| invalid_data("url nav inválida"))?;
            Some(
                AbiNavRequest::parse(text, NavMode::Push)
                    .map_err(|_| invalid_data("solicitud nav cross-origin inválida"))?,
            )
        }
        _ => return Err(invalid_data("bandera nav_request inválida")),
    };
    let pointer_capture = match c.read_u8()? {
        0 => None,
        1 => Some(false),
        2 => Some(true),
        _ => return Err(invalid_data("bandera pointer_capture inválida")),
    };
    let memory_bytes = c.read_u64()?;
    if memory_bytes > limits.max_memory_bytes as u64 {
        return Err(invalid_data("memoria lineal fuera de cuota"));
    }
    c.finish()?;
    Ok(AbiFrameReport {
        presented,
        events_consumed,
        logs,
        nav_request,
        gpu_submitted,
        pointer_capture,
        on_demand,
        memory_bytes,
    })
}
