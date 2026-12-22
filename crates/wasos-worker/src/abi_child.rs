use crate::{
    ABI_CPU_LIMIT_SECS, MAX_BYTES, ValidatedAbiModule, abi::AbiInstance, apply_sandbox_with_cpu,
};
use std::{
    collections::BTreeMap,
    ffi::OsString,
    io::{self, Read, Write},
    path::PathBuf,
    process::{Child, ChildStdin, Command, ExitCode, Stdio},
    sync::mpsc::{self, Receiver, RecvTimeoutError},
    thread,
    time::Duration,
};
use wasos_protocol::{
    ABI_EVENT_BYTES, ABI_MAX_NAV_BYTES, AbiError, AbiEvent, AbiFrameReport, AbiInstanceId,
    AbiLimits, AbiNavRequest, NavMode, Provider, SessionId,
};

pub const ABI_PROCESS_PROVIDER_ID: u64 = 20;
pub const MAX_ABI_IPC_BYTES: usize = 8 * 1024 * 1024;
const DEFAULT_SPAWN_TIMEOUT: Duration = Duration::from_secs(5);
const DEFAULT_FRAME_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_EVENTS_PER_STEP: usize = 4096;

const FRAME_HEADER_BYTES: usize = 5;
const TAG_SPAWN: u8 = 1;
const TAG_STEP: u8 = 2;
const TAG_DESTROY: u8 = 3;

const REP_SPAWN_OK: u8 = 1;
const REP_FRAME_OK: u8 = 2;
const REP_DESTROY_OK: u8 = 3;
const REP_ERR: u8 = 4;

fn encode_error(err: AbiError) -> u8 {
    match err {
        AbiError::InvalidLimits => 1,
        AbiError::InvalidEvent => 2,
        AbiError::InvalidModule => 3,
        AbiError::ForbiddenImport => 4,
        AbiError::MissingExport => 5,
        AbiError::MemoryOutOfBounds => 6,
        AbiError::OutOfFuel => 7,
        AbiError::InvalidSurfaceDimensions => 8,
        AbiError::InvalidLog => 9,
        AbiError::InvalidNavTarget => 10,
        AbiError::UserActivationRequired => 11,
        AbiError::InstanceLimitExceeded => 12,
        AbiError::InstanceNotFound => 13,
        AbiError::WrongOwner => 14,
        AbiError::ExecutionFailed => 15,
        AbiError::Unavailable => 16,
    }
}

fn decode_error(code: u8) -> Result<AbiError, io::Error> {
    match code {
        1 => Ok(AbiError::InvalidLimits),
        2 => Ok(AbiError::InvalidEvent),
        3 => Ok(AbiError::InvalidModule),
        4 => Ok(AbiError::ForbiddenImport),
        5 => Ok(AbiError::MissingExport),
        6 => Ok(AbiError::MemoryOutOfBounds),
        7 => Ok(AbiError::OutOfFuel),
        8 => Ok(AbiError::InvalidSurfaceDimensions),
        9 => Ok(AbiError::InvalidLog),
        10 => Ok(AbiError::InvalidNavTarget),
        11 => Ok(AbiError::UserActivationRequired),
        12 => Ok(AbiError::InstanceLimitExceeded),
        13 => Ok(AbiError::InstanceNotFound),
        14 => Ok(AbiError::WrongOwner),
        15 => Ok(AbiError::ExecutionFailed),
        16 => Ok(AbiError::Unavailable),
        _ => Err(invalid_data("código de error ABI desconocido")),
    }
}

fn invalid_data(msg: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}

fn write_frame(out: &mut impl Write, tag: u8, payload: &[u8]) -> io::Result<()> {
    if payload.len() > MAX_ABI_IPC_BYTES {
        return Err(invalid_data("trama IPC ABI excede el máximo permitido"));
    }
    let len = payload.len() as u32;
    let mut header = [0u8; FRAME_HEADER_BYTES];
    header[0] = tag;
    header[1..5].copy_from_slice(&len.to_le_bytes());
    out.write_all(&header)?;
    out.write_all(payload)?;
    out.flush()
}

fn read_frame(input: &mut impl Read) -> io::Result<Option<(u8, Vec<u8>)>> {
    let mut header = [0u8; FRAME_HEADER_BYTES];
    match input.read_exact(&mut header) {
        Ok(()) => {}
        Err(err) if err.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(err) => return Err(err),
    }
    let tag = header[0];
    let len = u32::from_le_bytes([header[1], header[2], header[3], header[4]]) as usize;
    if len > MAX_ABI_IPC_BYTES {
        return Err(invalid_data("trama IPC ABI entrante demasiado grande"));
    }
    let mut payload = vec![0u8; len];
    if len > 0 {
        input.read_exact(&mut payload)?;
    }
    Ok(Some((tag, payload)))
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

fn encode_spawn(
    owner: SessionId,
    width: u32,
    height: u32,
    limits: AbiLimits,
    wasm: &[u8],
) -> io::Result<Vec<u8>> {
    if wasm.len() > MAX_BYTES {
        return Err(invalid_data("módulo Wasm excede límite"));
    }
    let mut out = Vec::with_capacity(64 + wasm.len());
    out.extend_from_slice(&owner.0.to_le_bytes());
    out.extend_from_slice(&width.to_le_bytes());
    out.extend_from_slice(&height.to_le_bytes());
    out.extend_from_slice(&(limits.max_instances as u32).to_le_bytes());
    out.extend_from_slice(&(limits.max_memory_bytes as u64).to_le_bytes());
    out.extend_from_slice(&limits.max_fuel_per_init.to_le_bytes());
    out.extend_from_slice(&limits.max_fuel_per_frame.to_le_bytes());
    out.extend_from_slice(&limits.max_surface_width.to_le_bytes());
    out.extend_from_slice(&limits.max_surface_height.to_le_bytes());
    out.extend_from_slice(&(limits.max_log_bytes as u32).to_le_bytes());
    out.extend_from_slice(&(limits.max_logs_per_frame as u32).to_le_bytes());
    push_bytes(&mut out, wasm)?;
    Ok(out)
}

fn decode_spawn(payload: &[u8]) -> io::Result<(SessionId, u32, u32, AbiLimits, Vec<u8>)> {
    let mut c = Cursor::new(payload);
    let owner = SessionId(c.read_u64()?);
    let width = c.read_u32()?;
    let height = c.read_u32()?;
    let max_instances = c.read_u32()? as usize;
    let max_memory_bytes =
        usize::try_from(c.read_u64()?).map_err(|_| invalid_data("max_memory_bytes inválido"))?;
    let max_fuel_per_init = c.read_u64()?;
    let max_fuel_per_frame = c.read_u64()?;
    let max_surface_width = c.read_u32()?;
    let max_surface_height = c.read_u32()?;
    let max_log_bytes = c.read_u32()? as usize;
    let max_logs_per_frame = c.read_u32()? as usize;
    let wasm = c.read_bytes(MAX_BYTES)?.to_vec();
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
    .map_err(|_| invalid_data("límites ABI inválidos"))?;
    Ok((owner, width, height, limits, wasm))
}

fn encode_step(dt_ms: u32, now_ms: u64, events: &[AbiEvent]) -> io::Result<Vec<u8>> {
    if events.len() > MAX_EVENTS_PER_STEP {
        return Err(invalid_data("demasiados eventos en un frame"));
    }
    let mut out = Vec::with_capacity(16 + events.len() * ABI_EVENT_BYTES);
    out.extend_from_slice(&dt_ms.to_le_bytes());
    out.extend_from_slice(&now_ms.to_le_bytes());
    out.extend_from_slice(&(events.len() as u32).to_le_bytes());
    for ev in events {
        out.extend_from_slice(&ev.encode());
    }
    Ok(out)
}

fn decode_step(payload: &[u8]) -> io::Result<(u32, u64, Vec<AbiEvent>)> {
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
    c.finish()?;
    Ok((dt_ms, now_ms, events))
}

fn format_net_url(url: &wasos_protocol::NetUrl) -> String {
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

fn encode_frame_report(report: &AbiFrameReport) -> io::Result<Vec<u8>> {
    let mut out = Vec::with_capacity(64);
    out.extend_from_slice(&(report.events_consumed as u32).to_le_bytes());
    out.push(u8::from(report.gpu_submitted));
    match &report.presented {
        None => out.push(0),
        Some((w, h, rgba)) => {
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
    if out.len() > MAX_ABI_IPC_BYTES {
        return Err(invalid_data("reporte de frame excede límite IPC"));
    }
    Ok(out)
}

fn decode_frame_report(
    payload: &[u8],
    limits: &AbiLimits,
    max_events: usize,
    on_demand: bool,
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
            let w = c.read_u32()?;
            let h = c.read_u32()?;
            let expected = limits
                .validate_surface_bytes(w, h)
                .map_err(|_| invalid_data("dimensiones de superficie inválidas"))?;
            let rgba = c.read_bytes(expected)?;
            if rgba.len() != expected {
                return Err(invalid_data("tamaño RGBA no coincide con dimensiones"));
            }
            Some((w, h, rgba.to_vec()))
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
    c.finish()?;
    Ok(AbiFrameReport {
        presented,
        events_consumed,
        logs,
        nav_request,
        gpu_submitted,
        on_demand,
    })
}

/// Bucle principal del subproceso aislado de una instancia `wasos_v0` (`--abi-child`).
pub fn run_abi_child_stdio() -> ExitCode {
    if apply_sandbox_with_cpu(Some(ABI_CPU_LIMIT_SECS)).is_err() {
        return ExitCode::FAILURE;
    }
    let mut stdin = io::stdin().lock();
    let mut stdout = io::stdout().lock();
    if serve_abi_stdio(&mut stdin, &mut stdout).is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

pub(crate) fn serve_abi_stdio(input: &mut impl Read, output: &mut impl Write) -> io::Result<()> {
    let mut instance: Option<AbiInstance> = None;

    while let Some((tag, payload)) = read_frame(input)? {
        match tag {
            TAG_SPAWN => {
                if instance.is_some() {
                    write_frame(
                        output,
                        REP_ERR,
                        &[encode_error(AbiError::InstanceLimitExceeded)],
                    )?;
                    continue;
                }
                let (owner, width, height, limits, wasm) = decode_spawn(&payload)?;
                let spawn_res = ValidatedAbiModule::parse(&wasm).and_then(|validated| {
                    let engine = AbiInstance::build_engine(&limits)?;
                    AbiInstance::instantiate(
                        owner, &engine, &validated, limits, width, height, None, None, None, None,
                        None, None, None,
                    )
                });
                match spawn_res {
                    Ok(inst) => {
                        instance = Some(inst);
                        write_frame(output, REP_SPAWN_OK, &[])?;
                    }
                    Err(err) => {
                        write_frame(output, REP_ERR, &[encode_error(err)])?;
                    }
                }
            }
            TAG_STEP => {
                let (dt_ms, now_ms, events) = decode_step(&payload)?;
                let Some(inst) = instance.as_mut() else {
                    write_frame(output, REP_ERR, &[encode_error(AbiError::InstanceNotFound)])?;
                    continue;
                };
                match inst.step_frame(
                    dt_ms, now_ms, events, None, None, None, None, None, None, None,
                ) {
                    Ok(report) => {
                        let encoded = encode_frame_report(&report)?;
                        write_frame(output, REP_FRAME_OK, &encoded)?;
                    }
                    Err(err) => {
                        write_frame(output, REP_ERR, &[encode_error(err)])?;
                    }
                }
            }
            TAG_DESTROY => {
                drop(instance);
                write_frame(output, REP_DESTROY_OK, &[])?;
                return Ok(());
            }
            _ => return Err(invalid_data("comando IPC ABI desconocido")),
        }
    }
    Ok(())
}

struct ChildProcess {
    child: Option<Child>,
    pid: u32,
    stdin: Option<ChildStdin>,
    replies: Receiver<io::Result<Option<(u8, Vec<u8>)>>>,
}

impl ChildProcess {
    fn spawn(program: &PathBuf, args: &[OsString]) -> Result<Self, AbiError> {
        let mut child = Command::new(program)
            .args(args)
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| AbiError::Unavailable)?;
        let pid = child.id();
        let stdin = child.stdin.take().ok_or(AbiError::Unavailable)?;
        let mut stdout = child.stdout.take().ok_or(AbiError::Unavailable)?;
        let (tx, rx) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("wasos-abi-ipc".to_owned())
            .spawn(move || {
                loop {
                    let frame = read_frame(&mut stdout);
                    let stop = !matches!(frame, Ok(Some(_)));
                    if tx.send(frame).is_err() || stop {
                        break;
                    }
                }
            })
            .map_err(|_| {
                let _ = child.kill();
                let _ = child.wait();
                AbiError::Unavailable
            })?;
        Ok(Self {
            child: Some(child),
            pid,
            stdin: Some(stdin),
            replies: rx,
        })
    }

    fn exchange(
        &mut self,
        tag: u8,
        payload: &[u8],
        timeout: Duration,
    ) -> Result<(u8, Vec<u8>), AbiError> {
        let stdin = self.stdin.as_mut().ok_or(AbiError::ExecutionFailed)?;
        write_frame(stdin, tag, payload).map_err(|_| AbiError::ExecutionFailed)?;
        match self.replies.recv_timeout(timeout) {
            Ok(Ok(Some(frame))) => Ok(frame),
            Ok(Ok(None))
            | Ok(Err(_))
            | Err(RecvTimeoutError::Timeout)
            | Err(RecvTimeoutError::Disconnected) => Err(AbiError::ExecutionFailed),
        }
    }

    fn kill_and_wait(&mut self) {
        self.stdin.take();
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn shutdown_graceful(&mut self, timeout: Duration) {
        if let Some(mut stdin) = self.stdin.take()
            && write_frame(&mut stdin, TAG_DESTROY, &[]).is_ok()
        {
            let _ = self.replies.recv_timeout(timeout);
        }
        self.kill_and_wait();
    }
}

impl Drop for ChildProcess {
    fn drop(&mut self) {
        self.kill_and_wait();
    }
}

struct ManagedProcessInstance {
    on_demand: bool,
    owner: SessionId,
    process: ChildProcess,
}

/// Gestor multi-sesión que aísla cada instancia `wasos_v0` en un proceso hijo sandboxeado.
pub struct ProcessAbiManager {
    program: PathBuf,
    args: Vec<OsString>,
    limits: AbiLimits,
    spawn_timeout: Duration,
    frame_timeout: Duration,
    next_id: u64,
    instances: BTreeMap<u64, ManagedProcessInstance>,
}

impl Provider for ProcessAbiManager {
    fn id(&self) -> u64 {
        ABI_PROCESS_PROVIDER_ID
    }

    fn stop(&mut self) {
        self.clear_all();
    }
}

impl ProcessAbiManager {
    pub fn new(
        program: impl Into<PathBuf>,
        args: impl IntoIterator<Item = impl Into<OsString>>,
    ) -> Self {
        Self {
            program: program.into(),
            args: args.into_iter().map(Into::into).collect(),
            limits: AbiLimits::default(),
            spawn_timeout: DEFAULT_SPAWN_TIMEOUT,
            frame_timeout: DEFAULT_FRAME_TIMEOUT,
            next_id: 1,
            instances: BTreeMap::new(),
        }
    }

    pub fn with_limits(
        program: impl Into<PathBuf>,
        args: impl IntoIterator<Item = impl Into<OsString>>,
        limits: AbiLimits,
    ) -> Result<Self, AbiError> {
        let validated = AbiLimits::new(
            limits.max_instances,
            limits.max_memory_bytes,
            limits.max_fuel_per_init,
            limits.max_fuel_per_frame,
            limits.max_surface_width,
            limits.max_surface_height,
            limits.max_log_bytes,
            limits.max_logs_per_frame,
        )?;
        Ok(Self {
            program: program.into(),
            args: args.into_iter().map(Into::into).collect(),
            limits: validated,
            spawn_timeout: DEFAULT_SPAWN_TIMEOUT,
            frame_timeout: DEFAULT_FRAME_TIMEOUT,
            next_id: 1,
            instances: BTreeMap::new(),
        })
    }

    pub fn with_timeouts(mut self, spawn_timeout: Duration, frame_timeout: Duration) -> Self {
        self.spawn_timeout = spawn_timeout;
        self.frame_timeout = frame_timeout;
        self
    }

    pub fn active_instances(&self) -> usize {
        self.instances.len()
    }

    pub fn session_instances(&self, owner: SessionId) -> usize {
        self.instances
            .values()
            .filter(|entry| entry.owner == owner)
            .count()
    }

    pub fn child_pid(&self, caller: SessionId, id: AbiInstanceId) -> Option<u32> {
        let entry = self.instances.get(&id.0)?;
        (entry.owner == caller).then_some(entry.process.pid)
    }

    pub fn spawn(
        &mut self,
        owner: SessionId,
        bytes: &[u8],
        width: u32,
        height: u32,
    ) -> Result<AbiInstanceId, AbiError> {
        if self.instances.len() >= self.limits.max_instances {
            return Err(AbiError::InstanceLimitExceeded);
        }
        // El padre obtiene la marca del binario validado, nunca de la respuesta IPC.
        let on_demand = ValidatedAbiModule::parse(bytes)?.on_demand;
        let _ = self.limits.validate_surface_bytes(width, height)?;
        let next_id = self
            .next_id
            .checked_add(1)
            .ok_or(AbiError::InstanceLimitExceeded)?;

        let payload = encode_spawn(owner, width, height, self.limits, bytes)
            .map_err(|_| AbiError::InvalidModule)?;
        let mut process = ChildProcess::spawn(&self.program, &self.args)?;
        let (rep_tag, rep_payload) = match process.exchange(TAG_SPAWN, &payload, self.spawn_timeout)
        {
            Ok(reply) => reply,
            Err(err) => {
                process.kill_and_wait();
                return Err(err);
            }
        };
        match rep_tag {
            REP_SPAWN_OK if rep_payload.is_empty() => {
                let id = AbiInstanceId(self.next_id);
                self.next_id = next_id;
                self.instances.insert(
                    id.0,
                    ManagedProcessInstance {
                        owner,
                        process,
                        on_demand,
                    },
                );
                Ok(id)
            }
            REP_ERR if rep_payload.len() == 1 => {
                process.kill_and_wait();
                Err(decode_error(rep_payload[0]).unwrap_or(AbiError::ExecutionFailed))
            }
            _ => {
                process.kill_and_wait();
                Err(AbiError::ExecutionFailed)
            }
        }
    }

    pub fn step_frame(
        &mut self,
        caller: SessionId,
        id: AbiInstanceId,
        dt_ms: u32,
        now_ms: u64,
        events: Vec<AbiEvent>,
    ) -> Result<AbiFrameReport, AbiError> {
        let entry = self
            .instances
            .get_mut(&id.0)
            .ok_or(AbiError::InstanceNotFound)?;
        if entry.owner != caller {
            return Err(AbiError::WrongOwner);
        }
        let max_events = events.len();
        let payload = encode_step(dt_ms, now_ms, &events).map_err(|_| AbiError::InvalidEvent)?;
        let exchange_res = entry
            .process
            .exchange(TAG_STEP, &payload, self.frame_timeout);
        let (rep_tag, rep_payload) = match exchange_res {
            Ok(reply) => reply,
            Err(err) => {
                if let Some(mut dead) = self.instances.remove(&id.0) {
                    dead.process.kill_and_wait();
                }
                return Err(err);
            }
        };
        match rep_tag {
            REP_FRAME_OK => {
                match decode_frame_report(&rep_payload, &self.limits, max_events, entry.on_demand) {
                    Ok(report) => Ok(report),
                    Err(_) => {
                        if let Some(mut dead) = self.instances.remove(&id.0) {
                            dead.process.kill_and_wait();
                        }
                        Err(AbiError::ExecutionFailed)
                    }
                }
            }
            REP_ERR if rep_payload.len() == 1 => decode_error(rep_payload[0])
                .map_err(|_| {
                    if let Some(mut dead) = self.instances.remove(&id.0) {
                        dead.process.kill_and_wait();
                    }
                    AbiError::ExecutionFailed
                })
                .and_then(Err),
            _ => {
                if let Some(mut dead) = self.instances.remove(&id.0) {
                    dead.process.kill_and_wait();
                }
                Err(AbiError::ExecutionFailed)
            }
        }
    }

    pub fn destroy(&mut self, caller: SessionId, id: AbiInstanceId) -> Result<(), AbiError> {
        let owner = self
            .instances
            .get(&id.0)
            .ok_or(AbiError::InstanceNotFound)?
            .owner;
        if owner != caller {
            return Err(AbiError::WrongOwner);
        }
        if let Some(mut entry) = self.instances.remove(&id.0) {
            entry.process.shutdown_graceful(Duration::from_millis(200));
        }
        Ok(())
    }

    pub fn close_session(&mut self, session: SessionId) {
        let doomed: Vec<u64> = self
            .instances
            .iter()
            .filter_map(|(&id, entry)| (entry.owner == session).then_some(id))
            .collect();
        for id in doomed {
            if let Some(mut entry) = self.instances.remove(&id) {
                entry.process.kill_and_wait();
            }
        }
    }

    pub fn clear_all(&mut self) {
        let instances = std::mem::take(&mut self.instances);
        for (_, mut entry) in instances {
            entry.process.kill_and_wait();
        }
    }
}

impl Drop for ProcessAbiManager {
    fn drop(&mut self) {
        self.clear_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn abi_child_spawn_step_roundtrip() {
        let wasm = wat::parse_str(
            r#"(module
                (memory (export "memory") 1)
                (func (export "wasos_init") (param i32 i32))
                (func (export "wasos_frame") (param i32))
            )"#,
        )
        .unwrap();
        let limits = AbiLimits::default();
        let spawn = encode_spawn(SessionId(1), 4, 4, limits, &wasm).unwrap();
        let step = encode_step(16, 100, &[]).unwrap();

        let mut input = Vec::new();
        write_frame(&mut input, TAG_SPAWN, &spawn).unwrap();
        write_frame(&mut input, TAG_STEP, &step).unwrap();
        write_frame(&mut input, TAG_DESTROY, &[]).unwrap();

        let mut output = Vec::new();
        serve_abi_stdio(&mut input.as_slice(), &mut output).unwrap();
        let mut cursor = output.as_slice();
        assert_eq!(
            read_frame(&mut cursor).unwrap(),
            Some((REP_SPAWN_OK, vec![]))
        );
        let (rep_tag, rep_payload) = read_frame(&mut cursor).unwrap().unwrap();
        assert_eq!(rep_tag, REP_FRAME_OK);
        let report = decode_frame_report(&rep_payload, &limits, 0, false).unwrap();
        assert_eq!(report.events_consumed, 0);
        assert_eq!(
            read_frame(&mut cursor).unwrap(),
            Some((REP_DESTROY_OK, vec![]))
        );
    }

    #[test]
    fn abi_child_sandboxed_roundtrip() {
        if std::env::var_os("WASOS_ABI_SANDBOX_PROBE").is_some() {
            let wasm = wat::parse_str(
                r#"(module
                    (import "wasos_v0" "time_now_ms" (func $now (result i64)))
                    (memory (export "memory") 1)
                    (data (i32.const 16) "hello-seccomp")
                    (func (export "wasos_init") (param i32 i32))
                    (func (export "wasos_frame") (param i32) call $now drop)
                )"#,
            )
            .unwrap();
            let limits = AbiLimits::default();
            let spawn = encode_spawn(SessionId(1), 4, 4, limits, &wasm).unwrap();
            let step = encode_step(16, 100, &[]).unwrap();
            let mut input = Vec::new();
            write_frame(&mut input, TAG_SPAWN, &spawn).unwrap();
            write_frame(&mut input, TAG_STEP, &step).unwrap();
            write_frame(&mut input, TAG_DESTROY, &[]).unwrap();

            apply_sandbox_with_cpu(Some(ABI_CPU_LIMIT_SECS)).unwrap();
            let mut output = Vec::new();
            serve_abi_stdio(&mut input.as_slice(), &mut output).unwrap();
            let mut cursor = output.as_slice();
            assert_eq!(
                read_frame(&mut cursor).unwrap(),
                Some((REP_SPAWN_OK, vec![]))
            );
            let (rep_tag, _) = read_frame(&mut cursor).unwrap().unwrap();
            assert_eq!(rep_tag, REP_FRAME_OK);
            assert_eq!(
                read_frame(&mut cursor).unwrap(),
                Some((REP_DESTROY_OK, vec![]))
            );
            std::process::exit(0);
        }
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "abi_child::tests::abi_child_sandboxed_roundtrip"])
            .env("WASOS_ABI_SANDBOX_PROBE", "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "status={}\nstderr={}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
