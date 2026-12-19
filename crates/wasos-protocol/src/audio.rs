use crate::kernel::SessionId;

pub const AUDIO_MIN_SAMPLE_RATE_HZ: u32 = 8_000;
pub const AUDIO_MAX_SAMPLE_RATE_HZ: u32 = 96_000;
pub const AUDIO_DEFAULT_SAMPLE_RATE_HZ: u32 = 48_000;
pub const AUDIO_MAX_CHANNELS: u8 = 2;
pub const AUDIO_DEFAULT_MAX_STREAMS_PER_SESSION: usize = 4;
pub const AUDIO_DEFAULT_MAX_TOTAL_STREAMS: usize = 16;
pub const AUDIO_DEFAULT_RING_BUFFER_BYTES: usize = 256 * 1024;
pub const AUDIO_DEFAULT_MAX_SESSION_BUFFER_BYTES: usize = 512 * 1024;
pub const AUDIO_DEFAULT_MAX_TOTAL_BUFFER_BYTES: usize = 4 * 1024 * 1024;
pub const AUDIO_DEFAULT_MAX_WRITE_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AudioStreamId(pub u32);

impl AudioStreamId {
    pub const fn is_valid(self) -> bool {
        self.0 != 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioSampleFormat {
    PcmI16 = 1,
    PcmF32 = 2,
}

impl AudioSampleFormat {
    pub const fn from_u32(raw: u32) -> Option<Self> {
        match raw {
            1 => Some(Self::PcmI16),
            2 => Some(Self::PcmF32),
            _ => None,
        }
    }

    pub const fn to_u32(self) -> u32 {
        self as u32
    }

    pub const fn bytes_per_sample(self) -> usize {
        match self {
            Self::PcmI16 => 2,
            Self::PcmF32 => 4,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioFormat {
    pub sample_rate_hz: u32,
    pub channels: u8,
    pub sample_format: AudioSampleFormat,
}

impl AudioFormat {
    pub const fn new(
        sample_rate_hz: u32,
        channels: u8,
        sample_format: AudioSampleFormat,
    ) -> Result<Self, AudioError> {
        if sample_rate_hz < AUDIO_MIN_SAMPLE_RATE_HZ
            || sample_rate_hz > AUDIO_MAX_SAMPLE_RATE_HZ
            || channels == 0
            || channels > AUDIO_MAX_CHANNELS
        {
            return Err(AudioError::InvalidFormat);
        }
        Ok(Self {
            sample_rate_hz,
            channels,
            sample_format,
        })
    }

    pub const fn validate(&self, limits: &AudioLimits) -> Result<(), AudioError> {
        if self.sample_rate_hz < limits.min_sample_rate_hz
            || self.sample_rate_hz > limits.max_sample_rate_hz
            || self.sample_rate_hz < AUDIO_MIN_SAMPLE_RATE_HZ
            || self.sample_rate_hz > AUDIO_MAX_SAMPLE_RATE_HZ
            || self.channels == 0
            || self.channels > limits.max_channels
            || self.channels > AUDIO_MAX_CHANNELS
        {
            return Err(AudioError::InvalidFormat);
        }
        Ok(())
    }

    pub const fn bytes_per_frame(&self) -> usize {
        (self.channels as usize) * self.sample_format.bytes_per_sample()
    }

    pub fn frames_to_bytes(&self, frames: usize) -> Option<usize> {
        let bpf = self.bytes_per_frame();
        if bpf == 0 {
            return None;
        }
        frames.checked_mul(bpf)
    }

    pub fn bytes_to_frames(&self, bytes: usize) -> Result<usize, AudioError> {
        let bpf = self.bytes_per_frame();
        if bpf == 0 {
            return Err(AudioError::InvalidFormat);
        }
        if !bytes.is_multiple_of(bpf) {
            return Err(AudioError::MisalignedPcm);
        }
        Ok(bytes / bpf)
    }

    pub fn frames_to_ms(&self, frames: u64) -> Option<u64> {
        if self.sample_rate_hz == 0 {
            return None;
        }
        let ms = (frames as u128).checked_mul(1_000)? / (self.sample_rate_hz as u128);
        u64::try_from(ms).ok()
    }

    pub fn ms_to_frames(&self, ms: u64) -> Option<u64> {
        if self.sample_rate_hz == 0 {
            return None;
        }
        let frames = (ms as u128).checked_mul(self.sample_rate_hz as u128)? / 1_000;
        u64::try_from(frames).ok()
    }
}

impl Default for AudioFormat {
    fn default() -> Self {
        Self {
            sample_rate_hz: AUDIO_DEFAULT_SAMPLE_RATE_HZ,
            channels: AUDIO_MAX_CHANNELS,
            sample_format: AudioSampleFormat::PcmF32,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioLimits {
    pub min_sample_rate_hz: u32,
    pub max_sample_rate_hz: u32,
    pub max_channels: u8,
    pub max_streams_per_session: usize,
    pub max_total_streams: usize,
    pub max_ring_buffer_bytes: usize,
    pub max_session_buffer_bytes: usize,
    pub max_total_buffer_bytes: usize,
    pub max_write_bytes: usize,
}

impl AudioLimits {
    #[allow(clippy::too_many_arguments)]
    pub const fn new(
        min_sample_rate_hz: u32,
        max_sample_rate_hz: u32,
        max_channels: u8,
        max_streams_per_session: usize,
        max_total_streams: usize,
        max_ring_buffer_bytes: usize,
        max_session_buffer_bytes: usize,
        max_total_buffer_bytes: usize,
        max_write_bytes: usize,
    ) -> Result<Self, AudioError> {
        if min_sample_rate_hz == 0
            || min_sample_rate_hz < AUDIO_MIN_SAMPLE_RATE_HZ
            || max_sample_rate_hz > AUDIO_MAX_SAMPLE_RATE_HZ
            || min_sample_rate_hz > max_sample_rate_hz
            || max_channels == 0
            || max_channels > AUDIO_MAX_CHANNELS
            || max_streams_per_session == 0
            || max_total_streams == 0
            || max_streams_per_session > max_total_streams
            || max_ring_buffer_bytes == 0
            || max_write_bytes == 0
            || max_write_bytes > max_ring_buffer_bytes
            || max_ring_buffer_bytes > max_session_buffer_bytes
            || max_session_buffer_bytes > max_total_buffer_bytes
        {
            return Err(AudioError::InvalidLimits);
        }
        Ok(Self {
            min_sample_rate_hz,
            max_sample_rate_hz,
            max_channels,
            max_streams_per_session,
            max_total_streams,
            max_ring_buffer_bytes,
            max_session_buffer_bytes,
            max_total_buffer_bytes,
            max_write_bytes,
        })
    }

    pub fn validate_stream_config(
        &self,
        format: AudioFormat,
        ring_buffer_bytes: usize,
    ) -> Result<usize, AudioError> {
        format.validate(self)?;
        if ring_buffer_bytes == 0 {
            return Err(AudioError::InvalidArgument);
        }
        if ring_buffer_bytes > self.max_ring_buffer_bytes {
            return Err(AudioError::QuotaExceeded);
        }
        format.bytes_to_frames(ring_buffer_bytes)
    }

    pub fn validate_write(
        &self,
        format: AudioFormat,
        byte_len: usize,
    ) -> Result<usize, AudioError> {
        format.validate(self)?;
        if byte_len > self.max_write_bytes {
            return Err(AudioError::QuotaExceeded);
        }
        format.bytes_to_frames(byte_len)
    }
}

impl Default for AudioLimits {
    fn default() -> Self {
        Self {
            min_sample_rate_hz: AUDIO_MIN_SAMPLE_RATE_HZ,
            max_sample_rate_hz: AUDIO_MAX_SAMPLE_RATE_HZ,
            max_channels: AUDIO_MAX_CHANNELS,
            max_streams_per_session: AUDIO_DEFAULT_MAX_STREAMS_PER_SESSION,
            max_total_streams: AUDIO_DEFAULT_MAX_TOTAL_STREAMS,
            max_ring_buffer_bytes: AUDIO_DEFAULT_RING_BUFFER_BYTES,
            max_session_buffer_bytes: AUDIO_DEFAULT_MAX_SESSION_BUFFER_BYTES,
            max_total_buffer_bytes: AUDIO_DEFAULT_MAX_TOTAL_BUFFER_BYTES,
            max_write_bytes: AUDIO_DEFAULT_MAX_WRITE_BYTES,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioError {
    Unavailable,
    InvalidLimits,
    InvalidFormat,
    InvalidArgument,
    InvalidHandle,
    MisalignedPcm,
    WrongOwner,
    StreamNotFound,
    QuotaExceeded,
    BufferFull,
    OutputFailed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AudioStats {
    pub active_sessions: usize,
    pub active_streams: usize,
    pub buffered_bytes: usize,
    pub total_frames_written: u64,
    pub total_frames_played: u64,
    pub muted_sessions: usize,
    pub global_muted: bool,
}

pub trait AudioBridge {
    fn open_stream(
        &mut self,
        session: SessionId,
        format: AudioFormat,
        ring_buffer_bytes: usize,
    ) -> Result<AudioStreamId, AudioError>;
    fn write_pcm(
        &mut self,
        session: SessionId,
        stream: AudioStreamId,
        pcm_bytes: &[u8],
    ) -> Result<usize, AudioError>;
    fn clock_ms(&self, session: SessionId, stream: AudioStreamId) -> Result<u64, AudioError>;
    fn close_stream(&mut self, session: SessionId, stream: AudioStreamId)
    -> Result<(), AudioError>;
}
