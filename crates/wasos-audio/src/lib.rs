//! Servicio de audio PCM acotado y aislado por sesión de WasOS.

#![forbid(unsafe_code)]

pub mod pump;
pub use pump::AudioPump;

mod system;
pub use system::SystemAudioSink;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use wasos_protocol::{
    AudioBridge, AudioError, AudioFormat, AudioLimits, AudioStats, AudioStreamId, Provider,
    SessionId,
};

pub const AUDIO_PROVIDER_ID: u64 = 18;

/// Backend de salida de audio inyectable (real o doble de pruebas sin hardware).
pub trait AudioOutputSink: Send {
    fn render_pcm(
        &mut self,
        session: SessionId,
        stream: AudioStreamId,
        format: AudioFormat,
        pcm_bytes: &[u8],
    ) -> Result<usize, AudioError>;

    /// Muestras de entrada aún pendientes en la salida física, por canal.
    fn queued_frames(
        &self,
        _session: SessionId,
        _stream: AudioStreamId,
        _format: AudioFormat,
    ) -> Option<u64> {
        None
    }

    fn discard_queued(&mut self, _session: Option<SessionId>) {}

    fn on_stream_closed(&mut self, _session: SessionId, _stream: AudioStreamId) {}

    fn on_session_closed(&mut self, _session: SessionId) {}
}

/// Salida silenciosa que acepta y descarta todas las muestras.
#[derive(Default)]
pub struct NullAudioSink;

impl AudioOutputSink for NullAudioSink {
    fn render_pcm(
        &mut self,
        _session: SessionId,
        _stream: AudioStreamId,
        _format: AudioFormat,
        pcm_bytes: &[u8],
    ) -> Result<usize, AudioError> {
        Ok(pcm_bytes.len())
    }
}

/// Bloque PCM capturado por `RecordingAudioSink`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordedAudioChunk {
    pub session: SessionId,
    pub stream: AudioStreamId,
    pub format: AudioFormat,
    pub pcm_bytes: Vec<u8>,
}

/// Handle clonable para inspeccionar lo emitido hacia `RecordingAudioSink`.
#[derive(Clone, Default)]
pub struct RecordingAudioHandle {
    chunks: Arc<Mutex<Vec<RecordedAudioChunk>>>,
}

impl RecordingAudioHandle {
    pub fn chunks(&self) -> Vec<RecordedAudioChunk> {
        self.chunks.lock().expect("audio sink lock").clone()
    }

    pub fn pcm_for_stream(&self, stream: AudioStreamId) -> Vec<u8> {
        let mut out = Vec::new();
        for chunk in self.chunks.lock().expect("audio sink lock").iter() {
            if chunk.stream == stream {
                out.extend_from_slice(&chunk.pcm_bytes);
            }
        }
        out
    }

    pub fn pcm_for_session(&self, session: SessionId) -> Vec<u8> {
        let mut out = Vec::new();
        for chunk in self.chunks.lock().expect("audio sink lock").iter() {
            if chunk.session == session {
                out.extend_from_slice(&chunk.pcm_bytes);
            }
        }
        out
    }

    pub fn total_bytes(&self) -> usize {
        self.chunks
            .lock()
            .expect("audio sink lock")
            .iter()
            .map(|c| c.pcm_bytes.len())
            .sum()
    }

    pub fn clear(&self) {
        self.chunks.lock().expect("audio sink lock").clear();
    }
}

/// Salida de pruebas en memoria sin dependencia de hardware.
pub struct RecordingAudioSink {
    chunks: Arc<Mutex<Vec<RecordedAudioChunk>>>,
}

impl RecordingAudioSink {
    pub fn new() -> (Self, RecordingAudioHandle) {
        let chunks = Arc::new(Mutex::new(Vec::new()));
        (
            Self {
                chunks: Arc::clone(&chunks),
            },
            RecordingAudioHandle { chunks },
        )
    }
}

impl AudioOutputSink for RecordingAudioSink {
    fn render_pcm(
        &mut self,
        session: SessionId,
        stream: AudioStreamId,
        format: AudioFormat,
        pcm_bytes: &[u8],
    ) -> Result<usize, AudioError> {
        self.chunks
            .lock()
            .expect("audio sink lock")
            .push(RecordedAudioChunk {
                session,
                stream,
                format,
                pcm_bytes: pcm_bytes.to_vec(),
            });
        Ok(pcm_bytes.len())
    }
}

struct PcmRingBuffer {
    buf: Vec<u8>,
    read_pos: usize,
    len: usize,
}

impl PcmRingBuffer {
    fn new(capacity: usize) -> Self {
        Self {
            buf: vec![0u8; capacity],
            read_pos: 0,
            len: 0,
        }
    }

    fn capacity(&self) -> usize {
        self.buf.len()
    }

    fn len(&self) -> usize {
        self.len
    }

    fn free_bytes(&self) -> usize {
        self.buf.len().saturating_sub(self.len)
    }

    fn push(&mut self, data: &[u8]) -> Result<(), AudioError> {
        if data.len() > self.free_bytes() {
            return Err(AudioError::BufferFull);
        }
        let cap = self.buf.len();
        if cap == 0 || data.is_empty() {
            return Ok(());
        }
        let write_pos = (self.read_pos + self.len) % cap;
        let first = (cap - write_pos).min(data.len());
        self.buf[write_pos..write_pos + first].copy_from_slice(&data[..first]);
        let second = data.len() - first;
        if second > 0 {
            self.buf[..second].copy_from_slice(&data[first..]);
        }
        self.len += data.len();
        Ok(())
    }

    fn peek_into(&self, max_bytes: usize, out: &mut Vec<u8>) {
        out.clear();
        let n = self.len.min(max_bytes);
        if n == 0 {
            return;
        }
        let cap = self.buf.len();
        out.reserve(n);
        let first = (cap - self.read_pos).min(n);
        out.extend_from_slice(&self.buf[self.read_pos..self.read_pos + first]);
        let second = n - first;
        if second > 0 {
            out.extend_from_slice(&self.buf[..second]);
        }
    }

    fn consume(&mut self, n: usize) {
        let taken = n.min(self.len);
        let cap = self.buf.len();
        if cap > 0 {
            self.read_pos = (self.read_pos + taken) % cap;
        }
        self.len -= taken;
    }
}

struct StreamRecord {
    owner: SessionId,
    format: AudioFormat,
    ring: PcmRingBuffer,
    frames_written: u64,
    frames_played: u64,
    fractional_samples: u64,
}

/// Servicio de audio PCM con ring buffers aislados por sesión, reloj monotónico y cuotas.
pub struct AudioService {
    limits: AudioLimits,
    next_stream_id: u32,
    streams: BTreeMap<u32, StreamRecord>,
    session_streams: BTreeMap<u64, usize>,
    session_reserved_bytes: BTreeMap<u64, usize>,
    total_reserved_bytes: usize,
    buffered_bytes: usize,
    total_frames_written: u64,
    total_frames_played: u64,
    muted_sessions: BTreeSet<u64>,
    global_muted: bool,
    drain_buf: Vec<u8>,
    sink: Box<dyn AudioOutputSink>,
}

impl Default for AudioService {
    fn default() -> Self {
        Self::new()
    }
}

impl Provider for AudioService {
    fn id(&self) -> u64 {
        AUDIO_PROVIDER_ID
    }

    fn stop(&mut self) {
        self.clear_all();
    }
}

impl AudioService {
    pub fn new() -> Self {
        Self {
            limits: AudioLimits::default(),
            next_stream_id: 1,
            streams: BTreeMap::new(),
            session_streams: BTreeMap::new(),
            session_reserved_bytes: BTreeMap::new(),
            total_reserved_bytes: 0,
            buffered_bytes: 0,
            total_frames_written: 0,
            total_frames_played: 0,
            muted_sessions: BTreeSet::new(),
            global_muted: false,
            drain_buf: Vec::new(),
            sink: Box::new(NullAudioSink),
        }
    }

    pub fn with_limits(limits: AudioLimits) -> Result<Self, AudioError> {
        Self::with_sink(limits, Box::new(NullAudioSink))
    }

    pub fn with_system_output(limits: AudioLimits) -> Result<Self, AudioError> {
        Self::with_sink(limits, SystemAudioSink::open_or_null())
    }

    pub fn enable_system_output(&mut self) -> bool {
        if let Ok(sink) = SystemAudioSink::try_open() {
            self.sink = Box::new(sink);
            return true;
        }
        false
    }

    pub fn with_sink(
        limits: AudioLimits,
        sink: Box<dyn AudioOutputSink>,
    ) -> Result<Self, AudioError> {
        let validated = AudioLimits::new(
            limits.min_sample_rate_hz,
            limits.max_sample_rate_hz,
            limits.max_channels,
            limits.max_streams_per_session,
            limits.max_total_streams,
            limits.max_ring_buffer_bytes,
            limits.max_session_buffer_bytes,
            limits.max_total_buffer_bytes,
            limits.max_write_bytes,
        )?;
        Ok(Self {
            limits: validated,
            next_stream_id: 1,
            streams: BTreeMap::new(),
            session_streams: BTreeMap::new(),
            session_reserved_bytes: BTreeMap::new(),
            total_reserved_bytes: 0,
            buffered_bytes: 0,
            total_frames_written: 0,
            total_frames_played: 0,
            muted_sessions: BTreeSet::new(),
            global_muted: false,
            drain_buf: Vec::new(),
            sink,
        })
    }

    pub fn limits(&self) -> AudioLimits {
        self.limits
    }

    pub fn stats(&self) -> AudioStats {
        AudioStats {
            active_sessions: self.session_streams.len(),
            active_streams: self.streams.len(),
            buffered_bytes: self.buffered_bytes,
            total_frames_written: self.total_frames_written,
            total_frames_played: self.total_frames_played,
            muted_sessions: self.muted_sessions.len(),
            global_muted: self.global_muted,
        }
    }

    pub fn session_stream_count(&self, session: SessionId) -> usize {
        self.session_streams.get(&session.0).copied().unwrap_or(0)
    }

    pub fn session_reserved_bytes(&self, session: SessionId) -> usize {
        self.session_reserved_bytes
            .get(&session.0)
            .copied()
            .unwrap_or(0)
    }

    pub fn session_buffered_bytes(&self, session: SessionId) -> usize {
        self.streams
            .values()
            .filter(|rec| rec.owner == session)
            .map(|rec| rec.ring.len())
            .sum()
    }

    pub fn stream_pending(
        &self,
        session: SessionId,
        stream: AudioStreamId,
    ) -> Result<bool, AudioError> {
        let rec = self.record_for_owner(session, stream)?;
        Ok(rec.ring.len() != 0
            || self
                .sink
                .queued_frames(session, stream, rec.format)
                .unwrap_or(0)
                > 0)
    }

    pub fn buffered_bytes_for_stream(
        &self,
        session: SessionId,
        stream: AudioStreamId,
    ) -> Result<usize, AudioError> {
        let rec = self.record_for_owner(session, stream)?;
        Ok(rec.ring.len())
    }

    pub fn frames_played(
        &self,
        session: SessionId,
        stream: AudioStreamId,
    ) -> Result<u64, AudioError> {
        let rec = self.record_for_owner(session, stream)?;
        Ok(rec.frames_played)
    }

    pub fn set_session_muted(&mut self, session: SessionId, muted: bool) {
        if muted {
            self.muted_sessions.insert(session.0);
            self.sink.discard_queued(Some(session));
        } else {
            self.muted_sessions.remove(&session.0);
        }
    }

    pub fn is_session_muted(&self, session: SessionId) -> bool {
        self.muted_sessions.contains(&session.0)
    }

    pub fn set_global_muted(&mut self, muted: bool) {
        self.global_muted = muted;
        if muted {
            self.sink.discard_queued(None);
        }
    }

    pub fn is_global_muted(&self) -> bool {
        self.global_muted
    }

    pub fn drain_stream(
        &mut self,
        stream: AudioStreamId,
        max_frames: usize,
    ) -> Result<usize, AudioError> {
        if !stream.is_valid() {
            return Err(AudioError::InvalidHandle);
        }
        let rec = self
            .streams
            .get_mut(&stream.0)
            .ok_or(AudioError::StreamNotFound)?;
        let bpf = rec.format.bytes_per_frame();
        if bpf == 0 {
            return Err(AudioError::InvalidFormat);
        }
        if max_frames == 0 {
            return Ok(0);
        }
        let available_frames = rec.ring.len() / bpf;
        let frames_to_drain = available_frames.min(max_frames);
        if frames_to_drain == 0 {
            return Ok(0);
        }
        let byte_count = frames_to_drain
            .checked_mul(bpf)
            .ok_or(AudioError::InvalidArgument)?;
        let owner = rec.owner;
        let format = rec.format;
        let muted = self.global_muted || self.muted_sessions.contains(&owner.0);

        let accepted_bytes = if muted {
            rec.ring.consume(byte_count);
            byte_count
        } else {
            rec.ring.peek_into(byte_count, &mut self.drain_buf);
            let accepted = self
                .sink
                .render_pcm(owner, stream, format, &self.drain_buf)?;
            if accepted > self.drain_buf.len() || !accepted.is_multiple_of(bpf) {
                return Err(AudioError::OutputFailed);
            }
            rec.ring.consume(accepted);
            accepted
        };

        let accepted_frames = accepted_bytes / bpf;
        rec.frames_played = rec.frames_played.saturating_add(accepted_frames as u64);
        self.buffered_bytes = self.buffered_bytes.saturating_sub(accepted_bytes);
        self.total_frames_played = self
            .total_frames_played
            .saturating_add(accepted_frames as u64);
        Ok(accepted_frames)
    }

    /// Reloj de salida por formato. Una pausa larga no acumula deuda ilimitada.
    pub fn drain_elapsed(&mut self, elapsed: std::time::Duration) {
        let nanos = elapsed.as_nanos().min(100_000_000) as u64;
        let mut next = 0;
        while let Some((&id, rec)) = self.streams.range_mut(next..).next() {
            let samples = rec.fractional_samples + nanos * u64::from(rec.format.sample_rate_hz);
            rec.fractional_samples = samples % 1_000_000_000;
            let stream = AudioStreamId(id);
            let mut frames = samples / 1_000_000_000;
            // Mantener hasta 20 ms en el mezclador existente. El dispositivo, no el
            // ritmo de los fotogramas, indica cuántas muestras necesita reponer.
            if !self.global_muted
                && !self.muted_sessions.contains(&rec.owner.0)
                && let Some(queued) = self.sink.queued_frames(rec.owner, stream, rec.format)
            {
                frames = (u64::from(rec.format.sample_rate_hz) / 50).saturating_sub(queued);
            }
            let _ = self.drain_stream(stream, frames as usize);
            let Some(after) = id.checked_add(1) else {
                break;
            };
            next = after;
        }
    }

    pub fn drain_all(&mut self, max_frames_per_stream: usize) -> Result<usize, AudioError> {
        let ids: Vec<u32> = self.streams.keys().copied().collect();
        let mut total = 0usize;
        for id in ids {
            total =
                total.saturating_add(self.drain_stream(AudioStreamId(id), max_frames_per_stream)?);
        }
        Ok(total)
    }

    pub fn close_session(&mut self, session: SessionId) {
        let to_remove: Vec<u32> = self
            .streams
            .iter()
            .filter_map(|(id, rec)| (rec.owner == session).then_some(*id))
            .collect();
        for id in to_remove {
            if let Some(rec) = self.streams.remove(&id) {
                self.buffered_bytes = self.buffered_bytes.saturating_sub(rec.ring.len());
                self.total_reserved_bytes = self
                    .total_reserved_bytes
                    .saturating_sub(rec.ring.capacity());
                self.sink.on_stream_closed(session, AudioStreamId(id));
            }
        }
        self.session_streams.remove(&session.0);
        self.session_reserved_bytes.remove(&session.0);
        self.muted_sessions.remove(&session.0);
        self.sink.on_session_closed(session);
    }

    pub fn clear_all(&mut self) {
        let sessions: BTreeSet<u64> = self.session_streams.keys().copied().collect();
        for (id, rec) in std::mem::take(&mut self.streams) {
            self.sink.on_stream_closed(rec.owner, AudioStreamId(id));
        }
        for session_raw in sessions {
            self.sink.on_session_closed(SessionId(session_raw));
        }
        self.session_streams.clear();
        self.session_reserved_bytes.clear();
        self.muted_sessions.clear();
        self.total_reserved_bytes = 0;
        self.buffered_bytes = 0;
    }

    fn record_for_owner(
        &self,
        caller: SessionId,
        stream: AudioStreamId,
    ) -> Result<&StreamRecord, AudioError> {
        if !stream.is_valid() {
            return Err(AudioError::InvalidHandle);
        }
        let rec = self
            .streams
            .get(&stream.0)
            .ok_or(AudioError::StreamNotFound)?;
        if rec.owner != caller {
            return Err(AudioError::WrongOwner);
        }
        Ok(rec)
    }

    fn record_for_owner_mut(
        &mut self,
        caller: SessionId,
        stream: AudioStreamId,
    ) -> Result<&mut StreamRecord, AudioError> {
        if !stream.is_valid() {
            return Err(AudioError::InvalidHandle);
        }
        let rec = self
            .streams
            .get_mut(&stream.0)
            .ok_or(AudioError::StreamNotFound)?;
        if rec.owner != caller {
            return Err(AudioError::WrongOwner);
        }
        Ok(rec)
    }

    fn release_session_stream(&mut self, session: SessionId, capacity: usize, buffered: usize) {
        self.buffered_bytes = self.buffered_bytes.saturating_sub(buffered);
        self.total_reserved_bytes = self.total_reserved_bytes.saturating_sub(capacity);
        if let Some(count) = self.session_streams.get_mut(&session.0) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                self.session_streams.remove(&session.0);
            }
        }
        if let Some(reserved) = self.session_reserved_bytes.get_mut(&session.0) {
            *reserved = reserved.saturating_sub(capacity);
            if *reserved == 0 {
                self.session_reserved_bytes.remove(&session.0);
            }
        }
    }
}

impl AudioBridge for AudioService {
    fn open_stream(
        &mut self,
        session: SessionId,
        format: AudioFormat,
        ring_buffer_bytes: usize,
    ) -> Result<AudioStreamId, AudioError> {
        let _ = self
            .limits
            .validate_stream_config(format, ring_buffer_bytes)?;

        if self.streams.len() >= self.limits.max_total_streams {
            return Err(AudioError::QuotaExceeded);
        }
        let session_count = self.session_stream_count(session);
        if session_count >= self.limits.max_streams_per_session {
            return Err(AudioError::QuotaExceeded);
        }

        let session_reserved = self.session_reserved_bytes(session);
        let new_session_reserved = session_reserved
            .checked_add(ring_buffer_bytes)
            .ok_or(AudioError::QuotaExceeded)?;
        if new_session_reserved > self.limits.max_session_buffer_bytes {
            return Err(AudioError::QuotaExceeded);
        }
        let new_total_reserved = self
            .total_reserved_bytes
            .checked_add(ring_buffer_bytes)
            .ok_or(AudioError::QuotaExceeded)?;
        if new_total_reserved > self.limits.max_total_buffer_bytes {
            return Err(AudioError::QuotaExceeded);
        }

        let next_id = self
            .next_stream_id
            .checked_add(1)
            .ok_or(AudioError::QuotaExceeded)?;
        let id = AudioStreamId(self.next_stream_id);
        self.next_stream_id = next_id;

        self.streams.insert(
            id.0,
            StreamRecord {
                owner: session,
                format,
                ring: PcmRingBuffer::new(ring_buffer_bytes),
                frames_written: 0,
                frames_played: 0,
                fractional_samples: 0,
            },
        );
        self.session_streams.insert(session.0, session_count + 1);
        self.session_reserved_bytes
            .insert(session.0, new_session_reserved);
        self.total_reserved_bytes = new_total_reserved;
        Ok(id)
    }

    fn write_pcm(
        &mut self,
        session: SessionId,
        stream: AudioStreamId,
        pcm_bytes: &[u8],
    ) -> Result<usize, AudioError> {
        let format = self.record_for_owner(session, stream)?.format;
        let frames = self.limits.validate_write(format, pcm_bytes.len())?;
        if pcm_bytes.is_empty() {
            return Ok(0);
        }
        let rec = self.record_for_owner_mut(session, stream)?;
        rec.ring.push(pcm_bytes)?;
        rec.frames_written = rec.frames_written.saturating_add(frames as u64);
        self.buffered_bytes = self.buffered_bytes.saturating_add(pcm_bytes.len());
        self.total_frames_written = self.total_frames_written.saturating_add(frames as u64);
        Ok(frames)
    }

    fn clock_ms(&self, session: SessionId, stream: AudioStreamId) -> Result<u64, AudioError> {
        let rec = self.record_for_owner(session, stream)?;
        let queued = self
            .sink
            .queued_frames(session, stream, rec.format)
            .unwrap_or(0);
        rec.format
            .frames_to_ms(rec.frames_played.saturating_sub(queued))
            .ok_or(AudioError::InvalidFormat)
    }

    fn close_stream(
        &mut self,
        session: SessionId,
        stream: AudioStreamId,
    ) -> Result<(), AudioError> {
        let _ = self.record_for_owner(session, stream)?;
        let rec = self
            .streams
            .remove(&stream.0)
            .ok_or(AudioError::StreamNotFound)?;
        self.release_session_stream(session, rec.ring.capacity(), rec.ring.len());
        self.sink.on_stream_closed(session, stream);
        Ok(())
    }
}
