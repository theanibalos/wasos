//! Transporte por tuberías no bloqueantes con plazo absoluto para `wasos-media`.

use crate::protocol::{
    AudioFramePoll, AudioStreamInfo, DecodedAudioFrame, DecodedVideoFrame, HELPER_HEADER_BYTES,
    HELPER_PROTOCOL_VERSION, HelperHeader, IMAGE_DECODE_HEADER_BYTES,
    MEDIA_HELPER_DEFAULT_MAX_CHUNK_BYTES, MEDIA_HELPER_MAX_SOURCE_READS,
    MEDIA_HELPER_MAX_TOTAL_SOURCE_BYTES, Mp4ProbeResult, TAG_AUDIO_EOF, TAG_AUDIO_FRAME_OK,
    TAG_AUDIO_OPEN_OK, TAG_BYE, TAG_BYE_OK, TAG_DECODE_IMAGE, TAG_ERR, TAG_HELLO, TAG_HELLO_OK,
    TAG_IMAGE_OK, TAG_NEXT_AUDIO_FRAME, TAG_NEXT_VIDEO_FRAME, TAG_OPEN_AUDIO, TAG_OPEN_MP4,
    TAG_OPEN_VIDEO, TAG_RANGE_OK, TAG_RANGE_REQ, TAG_RELEASE_AUDIO_FRAME, TAG_RELEASE_OK,
    TAG_RELEASE_VIDEO_FRAME, TAG_SEEK, TAG_SEEK_OK, TAG_SOURCE_READ_REQ, TAG_SOURCE_READ_RES,
    TAG_TRACKS_OK, TAG_VIDEO_EOF, TAG_VIDEO_FRAME_OK, TAG_VIDEO_FRAME_SHM_OK, TAG_VIDEO_OPEN_OK,
    VideoFramePoll, VideoStreamInfo, decode_audio_frame_ok, decode_audio_open_ok, decode_hello_ok,
    decode_helper_err, decode_range_ok, decode_source_read_req, decode_tracks_ok,
    decode_video_frame_ok, decode_video_frame_shm_ok, decode_video_open_ok, encode_hello,
    encode_open_audio, encode_open_mp4, encode_open_video, encode_range_req, encode_release_audio,
    encode_release_video, encode_seek_payload, encode_source_read_res,
};
use std::io::{self, Read, Write};
#[cfg(target_os = "linux")]
use std::os::unix::io::{AsRawFd, FromRawFd, OwnedFd};
#[cfg(target_os = "linux")]
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use wasos_protocol::{
    AudioFormat, MediaDecoderId, MediaError, MediaFrameLeaseId, MediaGeneration, MediaLimits,
    MediaTrackLimits, SessionId,
};

#[cfg(target_os = "linux")]
const MEDIA_SHM_FD: libc::c_int = 3;

#[cfg(target_os = "linux")]
struct ShmRegion {
    fd: OwnedFd,
    ptr: *mut libc::c_void,
    len: usize,
}

// SAFETY: el mapeo de lectura y su fd se transfieren juntos a un único propietario.
// No hay afinidad de hilo en mmap/munmap ni se comparte el puntero entre lectores.
#[cfg(target_os = "linux")]
unsafe impl Send for ShmRegion {}

#[cfg(target_os = "linux")]
impl ShmRegion {
    fn create(len: usize) -> io::Result<Self> {
        if len == 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "len == 0"));
        }
        // SAFETY: `memfd_create` recibe un literal C válido terminado en NUL.
        let raw_fd = unsafe {
            libc::memfd_create(
                c"wasos-media-shm".as_ptr(),
                libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING,
            )
        };
        if raw_fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `raw_fd` es un descriptor propio recién creado.
        let fd = unsafe { OwnedFd::from_raw_fd(raw_fd) };
        let rc = unsafe { libc::ftruncate(fd.as_raw_fd(), len as libc::off_t) };
        if rc < 0 {
            return Err(io::Error::last_os_error());
        }
        let seals = libc::F_SEAL_SHRINK | libc::F_SEAL_GROW | libc::F_SEAL_SEAL;
        let seal_rc = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_ADD_SEALS, seals) };
        if seal_rc < 0 {
            return Err(io::Error::last_os_error());
        }
        let ptr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ,
                libc::MAP_SHARED,
                fd.as_raw_fd(),
                0,
            )
        };
        if ptr == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        Ok(Self { fd, ptr, len })
    }

    fn raw_fd(&self) -> libc::c_int {
        self.fd.as_raw_fd()
    }

    fn as_slice(&self) -> &[u8] {
        // SAFETY: `ptr` es un mapeo válido `PROT_READ` de `len` bytes sellado contra shrink/grow.
        unsafe { std::slice::from_raw_parts(self.ptr.cast::<u8>(), self.len) }
    }
}

#[cfg(target_os = "linux")]
impl Drop for ShmRegion {
    fn drop(&mut self) {
        if !self.ptr.is_null() && self.len > 0 {
            // SAFETY: `ptr` y `len` provienen de `mmap` en `ShmRegion::create`.
            unsafe {
                let _ = libc::munmap(self.ptr, self.len);
            }
            self.ptr = std::ptr::null_mut();
            self.len = 0;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TransportErrorKind {
    Timeout,
    Protocol,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TransportError {
    pub(crate) err: MediaError,
    pub(crate) kind: TransportErrorKind,
}

impl TransportError {
    fn timeout() -> Self {
        Self {
            err: MediaError::Crashed,
            kind: TransportErrorKind::Timeout,
        }
    }

    fn protocol(err: MediaError) -> Self {
        Self {
            err,
            kind: TransportErrorKind::Protocol,
        }
    }

    fn crashed() -> Self {
        Self {
            err: MediaError::Crashed,
            kind: TransportErrorKind::Other,
        }
    }
}

pub(crate) struct HelperProcess {
    pub(crate) child: Option<Arc<Mutex<Child>>>,
    stdin: Option<ChildStdin>,
    stdout: Option<ChildStdout>,
    #[cfg(target_os = "linux")]
    shm: Option<ShmRegion>,
    next_correlation: u64,
    max_payload_bytes: usize,
    io_timeout: Duration,
}

impl HelperProcess {
    fn shm_capacity(&self) -> usize {
        #[cfg(target_os = "linux")]
        {
            self.shm.as_ref().map_or(0, |s| s.len)
        }
        #[cfg(not(target_os = "linux"))]
        {
            0
        }
    }

    pub(crate) fn spawn_and_handshake(
        helper_path: &Path,
        io_timeout: Duration,
        max_payload_bytes: usize,
        max_frame_bytes: usize,
    ) -> Result<Self, TransportError> {
        #[cfg(target_os = "linux")]
        let shm = ShmRegion::create(max_frame_bytes).ok();
        #[cfg(not(target_os = "linux"))]
        let _ = max_frame_bytes;

        let mut cmd = Command::new(helper_path);
        cmd.env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());

        #[cfg(target_os = "linux")]
        if let Some(region) = shm.as_ref() {
            let src_fd = region.raw_fd();
            // SAFETY: solo ejecuta `dup2` y `fcntl` (async-signal-safe) antes de `exec`.
            unsafe {
                cmd.pre_exec(move || {
                    if src_fd != MEDIA_SHM_FD {
                        if libc::dup2(src_fd, MEDIA_SHM_FD) < 0 {
                            return Err(io::Error::last_os_error());
                        }
                    } else {
                        let flags = libc::fcntl(MEDIA_SHM_FD, libc::F_GETFD);
                        if flags < 0 {
                            return Err(io::Error::last_os_error());
                        }
                        if libc::fcntl(MEDIA_SHM_FD, libc::F_SETFD, flags & !libc::FD_CLOEXEC) < 0 {
                            return Err(io::Error::last_os_error());
                        }
                    }
                    Ok(())
                });
            }
        }

        let mut child = cmd.spawn().map_err(|_| TransportError::crashed())?;

        let stdin = child.stdin.take().ok_or_else(|| {
            let _ = child.kill();
            let _ = child.wait();
            TransportError::crashed()
        })?;
        let stdout = child.stdout.take().ok_or_else(|| {
            let _ = child.kill();
            let _ = child.wait();
            TransportError::crashed()
        })?;

        #[cfg(unix)]
        if let Err(err) = set_nonblocking(&stdin).and_then(|()| set_nonblocking(&stdout)) {
            let _ = err;
            let _ = child.kill();
            let _ = child.wait();
            return Err(TransportError::crashed());
        }

        let mut proc = Self {
            child: Some(Arc::new(Mutex::new(child))),
            stdin: Some(stdin),
            stdout: Some(stdout),
            #[cfg(target_os = "linux")]
            shm,
            next_correlation: 1,
            max_payload_bytes,
            io_timeout,
        };

        let deadline = Instant::now() + io_timeout;
        let hello = encode_hello(max_payload_bytes).map_err(TransportError::protocol)?;
        let corr = proc.next_corr();
        if let Err(err) = proc.write_frame(TAG_HELLO, corr, &hello, deadline) {
            proc.kill_and_reap();
            return Err(err);
        }
        let (hdr, payload) = match proc.read_frame(deadline) {
            Ok(v) => v,
            Err(err) => {
                proc.kill_and_reap();
                return Err(err);
            }
        };
        if hdr.correlation != corr || hdr.tag != TAG_HELLO_OK {
            proc.kill_and_reap();
            return Err(TransportError::protocol(if hdr.tag == TAG_ERR {
                MediaError::Unsupported
            } else {
                MediaError::InvalidPacket
            }));
        }
        let negotiated = match decode_hello_ok(&payload, max_payload_bytes) {
            Ok(n) => n,
            Err(err) => {
                proc.kill_and_reap();
                return Err(TransportError::protocol(err));
            }
        };
        proc.max_payload_bytes = negotiated;
        Ok(proc)
    }

    pub(crate) fn exchange_range(
        &mut self,
        offset: u64,
        data: &[u8],
    ) -> Result<(u64, Vec<u8>), TransportError> {
        let deadline = Instant::now() + self.io_timeout;
        let req = encode_range_req(offset, data, self.max_payload_bytes)
            .map_err(TransportError::protocol)?;
        let corr = self.next_corr();
        self.write_frame(TAG_RANGE_REQ, corr, &req, deadline)?;
        let (hdr, payload) = self.read_frame(deadline)?;
        if hdr.correlation != corr {
            return Err(TransportError::protocol(MediaError::InvalidPacket));
        }
        if hdr.tag != TAG_RANGE_OK {
            return Err(TransportError::protocol(MediaError::InvalidPacket));
        }
        decode_range_ok(&payload).map_err(TransportError::protocol)
    }

    pub(crate) fn probe_mp4_tracks(
        &mut self,
        source_size: u64,
        read_range: &mut dyn FnMut(u64, usize) -> Result<Vec<u8>, MediaError>,
        limits: &MediaLimits,
        track_limits: &MediaTrackLimits,
    ) -> Result<Mp4ProbeResult, TransportError> {
        let deadline = Instant::now() + self.io_timeout;
        let max_chunk = self
            .max_payload_bytes
            .saturating_sub(8)
            .min(MEDIA_HELPER_DEFAULT_MAX_CHUNK_BYTES);
        let req = encode_open_mp4(source_size, max_chunk).map_err(TransportError::protocol)?;
        let corr = self.next_corr();
        self.write_frame(TAG_OPEN_MP4, corr, &req, deadline)?;

        let mut reads = 0usize;
        let mut total_bytes = 0u64;
        loop {
            let (hdr, payload) = self.read_frame(deadline)?;
            if hdr.correlation != corr {
                return Err(TransportError::protocol(MediaError::InvalidPacket));
            }
            match hdr.tag {
                TAG_SOURCE_READ_REQ => {
                    reads += 1;
                    if reads > MEDIA_HELPER_MAX_SOURCE_READS {
                        return Err(TransportError::protocol(MediaError::QuotaExceeded));
                    }
                    let (offset, len) =
                        decode_source_read_req(&payload).map_err(TransportError::protocol)?;
                    if len == 0 || len as usize > max_chunk {
                        return Err(TransportError::protocol(MediaError::QuotaExceeded));
                    }
                    let end = offset
                        .checked_add(len as u64)
                        .ok_or_else(|| TransportError::protocol(MediaError::InvalidRange))?;
                    if end > source_size {
                        return Err(TransportError::protocol(MediaError::InvalidRange));
                    }
                    total_bytes = total_bytes
                        .checked_add(len as u64)
                        .ok_or_else(|| TransportError::protocol(MediaError::QuotaExceeded))?;
                    if total_bytes > MEDIA_HELPER_MAX_TOTAL_SOURCE_BYTES {
                        return Err(TransportError::protocol(MediaError::QuotaExceeded));
                    }
                    let bytes =
                        read_range(offset, len as usize).map_err(TransportError::protocol)?;
                    if bytes.len() > len as usize {
                        return Err(TransportError::protocol(MediaError::QuotaExceeded));
                    }
                    let res = encode_source_read_res(offset, &bytes, self.max_payload_bytes)
                        .map_err(TransportError::protocol)?;
                    self.write_frame(TAG_SOURCE_READ_RES, corr, &res, deadline)?;
                }
                TAG_TRACKS_OK => {
                    return decode_tracks_ok(&payload, limits, track_limits)
                        .map_err(TransportError::protocol);
                }
                TAG_ERR => {
                    return Err(TransportError::protocol(decode_helper_err(&payload)));
                }
                _ => return Err(TransportError::protocol(MediaError::InvalidPacket)),
            }
        }
    }

    pub(crate) fn open_h264_video(
        &mut self,
        source_size: u64,
        read_range: &mut dyn FnMut(u64, usize) -> Result<Vec<u8>, MediaError>,
        limits: &MediaLimits,
    ) -> Result<VideoStreamInfo, TransportError> {
        let deadline = Instant::now() + self.io_timeout;
        let max_chunk = self
            .max_payload_bytes
            .saturating_sub(8)
            .min(MEDIA_HELPER_DEFAULT_MAX_CHUNK_BYTES);
        let req =
            encode_open_video(source_size, max_chunk, limits).map_err(TransportError::protocol)?;
        let corr = self.next_corr();
        self.write_frame(TAG_OPEN_VIDEO, corr, &req, deadline)?;

        let mut reads = 0usize;
        let mut total_bytes = 0u64;
        loop {
            let (hdr, payload) = self.read_frame(deadline)?;
            if hdr.correlation != corr {
                return Err(TransportError::protocol(MediaError::InvalidPacket));
            }
            match hdr.tag {
                TAG_SOURCE_READ_REQ => {
                    self.serve_source_read(
                        corr,
                        &payload,
                        source_size,
                        max_chunk,
                        &mut reads,
                        &mut total_bytes,
                        read_range,
                        deadline,
                    )?;
                }
                TAG_VIDEO_OPEN_OK => {
                    return decode_video_open_ok(
                        &payload,
                        limits,
                        self.max_payload_bytes,
                        self.shm_capacity(),
                    )
                    .map_err(TransportError::protocol);
                }
                TAG_ERR => {
                    return Err(TransportError::protocol(decode_helper_err(&payload)));
                }
                _ => return Err(TransportError::protocol(MediaError::InvalidPacket)),
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn next_video_frame(
        &mut self,
        session: SessionId,
        decoder: MediaDecoderId,
        source_size: u64,
        expected: &VideoStreamInfo,
        read_range: &mut dyn FnMut(u64, usize) -> Result<Vec<u8>, MediaError>,
        limits: &MediaLimits,
        reads: &mut usize,
        total_bytes: &mut u64,
    ) -> Result<VideoFramePoll, TransportError> {
        let deadline = Instant::now() + self.io_timeout;
        let max_chunk = self
            .max_payload_bytes
            .saturating_sub(8)
            .min(MEDIA_HELPER_DEFAULT_MAX_CHUNK_BYTES);
        let corr = self.next_corr();
        self.write_frame(TAG_NEXT_VIDEO_FRAME, corr, &[], deadline)?;

        loop {
            let (hdr, payload) = self.read_frame(deadline)?;
            if hdr.correlation != corr {
                return Err(TransportError::protocol(MediaError::InvalidPacket));
            }
            match hdr.tag {
                TAG_SOURCE_READ_REQ => {
                    self.serve_source_read(
                        corr,
                        &payload,
                        source_size,
                        max_chunk,
                        reads,
                        total_bytes,
                        read_range,
                        deadline,
                    )?;
                }
                TAG_VIDEO_FRAME_OK => {
                    let frame: DecodedVideoFrame =
                        decode_video_frame_ok(payload, session, decoder, expected, limits)
                            .map_err(TransportError::protocol)?;
                    return Ok(VideoFramePoll::Frame(frame));
                }
                TAG_VIDEO_FRAME_SHM_OK => {
                    #[cfg(target_os = "linux")]
                    {
                        let Some(shm) = self.shm.as_ref() else {
                            return Err(TransportError::protocol(MediaError::Unavailable));
                        };
                        let frame: DecodedVideoFrame = decode_video_frame_shm_ok(
                            &payload,
                            shm.as_slice(),
                            session,
                            decoder,
                            expected,
                            limits,
                        )
                        .map_err(TransportError::protocol)?;
                        return Ok(VideoFramePoll::Frame(frame));
                    }
                    #[cfg(not(target_os = "linux"))]
                    {
                        return Err(TransportError::protocol(MediaError::Unsupported));
                    }
                }
                TAG_VIDEO_EOF => {
                    if !payload.is_empty() {
                        return Err(TransportError::protocol(MediaError::InvalidPacket));
                    }
                    return Ok(VideoFramePoll::Eof);
                }
                TAG_ERR => {
                    return Err(TransportError::protocol(decode_helper_err(&payload)));
                }
                _ => return Err(TransportError::protocol(MediaError::InvalidPacket)),
            }
        }
    }

    pub(crate) fn seek_streams(
        &mut self,
        source_size: u64,
        position_ms: u64,
        read_range: &mut dyn FnMut(u64, usize) -> Result<Vec<u8>, MediaError>,
        reads: &mut usize,
        total_bytes: &mut u64,
    ) -> Result<(), TransportError> {
        let deadline = Instant::now() + self.io_timeout;
        let max_chunk = MEDIA_HELPER_DEFAULT_MAX_CHUNK_BYTES.min(self.max_payload_bytes / 2);
        let req = encode_seek_payload(position_ms);
        let corr = self.next_corr();
        self.write_frame(TAG_SEEK, corr, &req, deadline)?;
        loop {
            let (hdr, payload) = self.read_frame(deadline)?;
            if hdr.correlation != corr {
                return Err(TransportError::protocol(MediaError::InvalidPacket));
            }
            match hdr.tag {
                TAG_SOURCE_READ_REQ => {
                    self.serve_source_read(
                        corr,
                        &payload,
                        source_size,
                        max_chunk,
                        reads,
                        total_bytes,
                        read_range,
                        deadline,
                    )?;
                }
                TAG_SEEK_OK if payload.is_empty() => return Ok(()),
                TAG_ERR => return Err(TransportError::protocol(decode_helper_err(&payload))),
                _ => return Err(TransportError::protocol(MediaError::InvalidPacket)),
            }
        }
    }

    pub(crate) fn decode_image(
        &mut self,
        encoded: &[u8],
        max_width: u32,
        max_height: u32,
    ) -> Result<(u32, u32, Vec<u8>), TransportError> {
        if encoded.is_empty()
            || encoded.len().saturating_add(IMAGE_DECODE_HEADER_BYTES) > self.max_payload_bytes
        {
            return Err(TransportError::protocol(MediaError::InvalidConfig));
        }
        let mut req = Vec::with_capacity(IMAGE_DECODE_HEADER_BYTES + encoded.len());
        req.extend_from_slice(&max_width.to_le_bytes());
        req.extend_from_slice(&max_height.to_le_bytes());
        req.extend_from_slice(&(encoded.len() as u32).to_le_bytes());
        req.extend_from_slice(encoded);
        let deadline = Instant::now() + self.io_timeout;
        let corr = self.next_corr();
        self.write_frame(TAG_DECODE_IMAGE, corr, &req, deadline)?;
        let (hdr, payload) = self.read_frame(deadline)?;
        if hdr.correlation != corr {
            return Err(TransportError::protocol(MediaError::InvalidPacket));
        }
        match hdr.tag {
            TAG_IMAGE_OK => {
                if payload.len() < IMAGE_DECODE_HEADER_BYTES {
                    return Err(TransportError::protocol(MediaError::InvalidPacket));
                }
                let w = u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]);
                let h = u32::from_le_bytes([payload[4], payload[5], payload[6], payload[7]]);
                let rgba_len =
                    u32::from_le_bytes([payload[8], payload[9], payload[10], payload[11]]) as usize;
                let expected = (w as usize)
                    .checked_mul(h as usize)
                    .and_then(|p| p.checked_mul(4))
                    .ok_or_else(|| TransportError::protocol(MediaError::InvalidDimensions))?;
                if w == 0
                    || h == 0
                    || w > max_width
                    || h > max_height
                    || rgba_len != expected
                    || payload.len() != IMAGE_DECODE_HEADER_BYTES + rgba_len
                {
                    return Err(TransportError::protocol(MediaError::InvalidPacket));
                }
                Ok((w, h, payload[IMAGE_DECODE_HEADER_BYTES..].to_vec()))
            }
            TAG_ERR => Err(TransportError::protocol(decode_helper_err(&payload))),
            _ => Err(TransportError::protocol(MediaError::InvalidPacket)),
        }
    }

    pub(crate) fn release_video_frame(
        &mut self,
        lease_id: MediaFrameLeaseId,
        generation: MediaGeneration,
    ) -> Result<(), TransportError> {
        let deadline = Instant::now() + self.io_timeout;
        let req = encode_release_video(lease_id, generation);
        let corr = self.next_corr();
        self.write_frame(TAG_RELEASE_VIDEO_FRAME, corr, &req, deadline)?;
        let (hdr, payload) = self.read_frame(deadline)?;
        if hdr.correlation != corr {
            return Err(TransportError::protocol(MediaError::InvalidPacket));
        }
        match hdr.tag {
            TAG_RELEASE_OK if payload.is_empty() => Ok(()),
            TAG_ERR => Err(TransportError::protocol(decode_helper_err(&payload))),
            _ => Err(TransportError::protocol(MediaError::InvalidPacket)),
        }
    }

    pub(crate) fn open_aac_audio(
        &mut self,
        source_size: u64,
        target_format: AudioFormat,
        max_queued_bytes: usize,
        read_range: &mut dyn FnMut(u64, usize) -> Result<Vec<u8>, MediaError>,
    ) -> Result<AudioStreamInfo, TransportError> {
        let deadline = Instant::now() + self.io_timeout;
        let max_chunk = self
            .max_payload_bytes
            .saturating_sub(8)
            .min(MEDIA_HELPER_DEFAULT_MAX_CHUNK_BYTES);
        let (req, max_audio_bytes) =
            encode_open_audio(source_size, max_chunk, target_format, max_queued_bytes)
                .map_err(TransportError::protocol)?;
        let corr = self.next_corr();
        self.write_frame(TAG_OPEN_AUDIO, corr, &req, deadline)?;

        let mut reads = 0usize;
        let mut total_bytes = 0u64;
        loop {
            let (hdr, payload) = self.read_frame(deadline)?;
            if hdr.correlation != corr {
                return Err(TransportError::protocol(MediaError::InvalidPacket));
            }
            match hdr.tag {
                TAG_SOURCE_READ_REQ => {
                    self.serve_source_read(
                        corr,
                        &payload,
                        source_size,
                        max_chunk,
                        &mut reads,
                        &mut total_bytes,
                        read_range,
                        deadline,
                    )?;
                }
                TAG_AUDIO_OPEN_OK => {
                    return decode_audio_open_ok(
                        &payload,
                        target_format,
                        max_audio_bytes,
                        self.max_payload_bytes,
                    )
                    .map_err(TransportError::protocol);
                }
                TAG_ERR => {
                    return Err(TransportError::protocol(decode_helper_err(&payload)));
                }
                _ => return Err(TransportError::protocol(MediaError::InvalidPacket)),
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn next_audio_frame(
        &mut self,
        session: SessionId,
        decoder: MediaDecoderId,
        source_size: u64,
        expected: &AudioStreamInfo,
        read_range: &mut dyn FnMut(u64, usize) -> Result<Vec<u8>, MediaError>,
        limits: &MediaLimits,
        reads: &mut usize,
        total_bytes: &mut u64,
    ) -> Result<AudioFramePoll, TransportError> {
        let deadline = Instant::now() + self.io_timeout;
        let max_chunk = self
            .max_payload_bytes
            .saturating_sub(8)
            .min(MEDIA_HELPER_DEFAULT_MAX_CHUNK_BYTES);
        let corr = self.next_corr();
        self.write_frame(TAG_NEXT_AUDIO_FRAME, corr, &[], deadline)?;

        loop {
            let (hdr, payload) = self.read_frame(deadline)?;
            if hdr.correlation != corr {
                return Err(TransportError::protocol(MediaError::InvalidPacket));
            }
            match hdr.tag {
                TAG_SOURCE_READ_REQ => {
                    self.serve_source_read(
                        corr,
                        &payload,
                        source_size,
                        max_chunk,
                        reads,
                        total_bytes,
                        read_range,
                        deadline,
                    )?;
                }
                TAG_AUDIO_FRAME_OK => {
                    let frame: DecodedAudioFrame =
                        decode_audio_frame_ok(payload, session, decoder, expected, limits)
                            .map_err(TransportError::protocol)?;
                    return Ok(AudioFramePoll::Frame(frame));
                }
                TAG_AUDIO_EOF => {
                    if !payload.is_empty() {
                        return Err(TransportError::protocol(MediaError::InvalidPacket));
                    }
                    return Ok(AudioFramePoll::Eof);
                }
                TAG_ERR => {
                    return Err(TransportError::protocol(decode_helper_err(&payload)));
                }
                _ => return Err(TransportError::protocol(MediaError::InvalidPacket)),
            }
        }
    }

    pub(crate) fn release_audio_frame(
        &mut self,
        lease_id: MediaFrameLeaseId,
        generation: MediaGeneration,
    ) -> Result<(), TransportError> {
        let deadline = Instant::now() + self.io_timeout;
        let req = encode_release_audio(lease_id, generation);
        let corr = self.next_corr();
        self.write_frame(TAG_RELEASE_AUDIO_FRAME, corr, &req, deadline)?;
        let (hdr, payload) = self.read_frame(deadline)?;
        if hdr.correlation != corr {
            return Err(TransportError::protocol(MediaError::InvalidPacket));
        }
        match hdr.tag {
            TAG_RELEASE_OK if payload.is_empty() => Ok(()),
            TAG_ERR => Err(TransportError::protocol(decode_helper_err(&payload))),
            _ => Err(TransportError::protocol(MediaError::InvalidPacket)),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn serve_source_read(
        &mut self,
        corr: u64,
        payload: &[u8],
        source_size: u64,
        max_chunk: usize,
        reads: &mut usize,
        total_bytes: &mut u64,
        read_range: &mut dyn FnMut(u64, usize) -> Result<Vec<u8>, MediaError>,
        deadline: Instant,
    ) -> Result<(), TransportError> {
        *reads += 1;
        if *reads > MEDIA_HELPER_MAX_SOURCE_READS {
            return Err(TransportError::protocol(MediaError::QuotaExceeded));
        }
        let (offset, len) = decode_source_read_req(payload).map_err(TransportError::protocol)?;
        if len == 0 || len as usize > max_chunk {
            return Err(TransportError::protocol(MediaError::QuotaExceeded));
        }
        let end = offset
            .checked_add(len as u64)
            .ok_or_else(|| TransportError::protocol(MediaError::InvalidRange))?;
        if end > source_size {
            return Err(TransportError::protocol(MediaError::InvalidRange));
        }
        *total_bytes = (*total_bytes)
            .checked_add(len as u64)
            .ok_or_else(|| TransportError::protocol(MediaError::QuotaExceeded))?;
        if *total_bytes > MEDIA_HELPER_MAX_TOTAL_SOURCE_BYTES {
            return Err(TransportError::protocol(MediaError::QuotaExceeded));
        }
        let bytes = read_range(offset, len as usize).map_err(TransportError::protocol)?;
        if bytes.len() > len as usize {
            return Err(TransportError::protocol(MediaError::QuotaExceeded));
        }
        let res = encode_source_read_res(offset, &bytes, self.max_payload_bytes)
            .map_err(TransportError::protocol)?;
        self.write_frame(TAG_SOURCE_READ_RES, corr, &res, deadline)
    }

    /// Cierra limpiamente intentando `TAG_BYE` dentro del plazo absoluto y recoge siempre al hijo.
    pub(crate) fn close_and_reap(mut self) {
        let deadline = Instant::now() + self.io_timeout.min(Duration::from_millis(500));
        let corr = self.next_corr();
        if self.write_frame(TAG_BYE, corr, &[], deadline).is_ok()
            && let Ok((hdr, _)) = self.read_frame(deadline)
            && hdr.tag == TAG_BYE_OK
            && hdr.correlation == corr
        {
            // Saludo de cierre confirmado; cerrar extremos y esperar salida.
        }
        drop(self.stdin.take());
        drop(self.stdout.take());
        if let Some(child) = self.child.take() {
            let mut child = child.lock().unwrap_or_else(|e| e.into_inner());
            while Instant::now() < deadline {
                match child.try_wait() {
                    Ok(Some(_)) => {
                        #[cfg(target_os = "linux")]
                        let _ = self.shm.take();
                        return;
                    }
                    Ok(None) => std::thread::sleep(Duration::from_millis(2)),
                    Err(_) => break,
                }
            }
            let _ = child.kill();
            let _ = child.wait();
        }
        #[cfg(target_os = "linux")]
        let _ = self.shm.take();
    }

    fn kill_and_reap(&mut self) {
        drop(self.stdin.take());
        drop(self.stdout.take());
        if let Some(child) = self.child.take() {
            let mut child = child.lock().unwrap_or_else(|e| e.into_inner());
            let _ = child.kill();
            let _ = child.wait();
        }
        #[cfg(target_os = "linux")]
        let _ = self.shm.take();
    }

    fn next_corr(&mut self) -> u64 {
        let id = self.next_correlation;
        self.next_correlation = self.next_correlation.wrapping_add(1).max(1);
        id
    }

    fn write_frame(
        &mut self,
        tag: u8,
        correlation: u64,
        payload: &[u8],
        deadline: Instant,
    ) -> Result<(), TransportError> {
        let header = HelperHeader {
            version: HELPER_PROTOCOL_VERSION,
            tag,
            correlation,
            payload_len: payload.len(),
        }
        .encode()
        .map_err(TransportError::protocol)?;
        let Some(stdin) = self.stdin.as_mut() else {
            return Err(TransportError::crashed());
        };
        write_all_deadline(stdin, &header, deadline)?;
        if !payload.is_empty() {
            write_all_deadline(stdin, payload, deadline)?;
        }
        Ok(())
    }

    fn read_frame(&mut self, deadline: Instant) -> Result<(HelperHeader, Vec<u8>), TransportError> {
        let Some(stdout) = self.stdout.as_mut() else {
            return Err(TransportError::crashed());
        };
        let mut header_buf = [0u8; HELPER_HEADER_BYTES];
        read_exact_deadline(stdout, &mut header_buf, deadline)?;
        let header = HelperHeader::decode(&header_buf, self.max_payload_bytes)
            .map_err(TransportError::protocol)?;
        let mut payload = vec![0u8; header.payload_len];
        if !payload.is_empty() {
            read_exact_deadline(stdout, &mut payload, deadline)?;
        }
        Ok((header, payload))
    }
}

impl Drop for HelperProcess {
    fn drop(&mut self) {
        self.kill_and_reap();
    }
}

#[cfg(unix)]
fn set_nonblocking(fd_owner: &impl std::os::unix::io::AsRawFd) -> io::Result<()> {
    let fd = fd_owner.as_raw_fd();
    // SAFETY: `fd` pertenece al extremo de tubería vivo pasado por referencia.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 {
        return Err(io::Error::last_os_error());
    }
    let rc = unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) };
    if rc < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(unix)]
fn poll_fd(
    fd_owner: &impl std::os::unix::io::AsRawFd,
    events: libc::c_short,
    deadline: Instant,
) -> Result<(), TransportError> {
    loop {
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            return Err(TransportError::timeout());
        };
        let timeout_ms = remaining.as_millis().clamp(1, i32::MAX as u128) as libc::c_int;
        let mut pfd = libc::pollfd {
            fd: fd_owner.as_raw_fd(),
            events,
            revents: 0,
        };
        // SAFETY: `pfd` es una estructura válida en la pila con longitud 1.
        let rc = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
        if rc > 0 {
            if pfd.revents & libc::POLLNVAL != 0 {
                return Err(TransportError::crashed());
            }
            if events == libc::POLLOUT && pfd.revents & (libc::POLLERR | libc::POLLHUP) != 0 {
                return Err(TransportError::crashed());
            }
            return Ok(());
        }
        if rc == 0 {
            return Err(TransportError::timeout());
        }
        let err = io::Error::last_os_error();
        if err.kind() == io::ErrorKind::Interrupted {
            continue;
        }
        return Err(TransportError::crashed());
    }
}

#[cfg(unix)]
fn write_all_deadline(
    stdin: &mut ChildStdin,
    mut buf: &[u8],
    deadline: Instant,
) -> Result<(), TransportError> {
    while !buf.is_empty() {
        if Instant::now() >= deadline {
            return Err(TransportError::timeout());
        }
        match stdin.write(buf) {
            Ok(0) => return Err(TransportError::crashed()),
            Ok(n) => buf = &buf[n..],
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                poll_fd(stdin, libc::POLLOUT, deadline)?;
            }
            Err(_) => return Err(TransportError::crashed()),
        }
    }
    Ok(())
}

#[cfg(unix)]
fn read_exact_deadline(
    stdout: &mut ChildStdout,
    mut buf: &mut [u8],
    deadline: Instant,
) -> Result<(), TransportError> {
    while !buf.is_empty() {
        if Instant::now() >= deadline {
            return Err(TransportError::timeout());
        }
        match stdout.read(buf) {
            Ok(0) => return Err(TransportError::crashed()),
            Ok(n) => buf = &mut buf[n..],
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                poll_fd(stdout, libc::POLLIN, deadline)?;
            }
            Err(_) => return Err(TransportError::crashed()),
        }
    }
    Ok(())
}

#[cfg(not(unix))]
fn write_all_deadline(
    stdin: &mut ChildStdin,
    buf: &[u8],
    deadline: Instant,
) -> Result<(), TransportError> {
    if Instant::now() >= deadline {
        return Err(TransportError::timeout());
    }
    stdin.write_all(buf).map_err(|_| TransportError::crashed())
}

#[cfg(not(unix))]
fn read_exact_deadline(
    stdout: &mut ChildStdout,
    buf: &mut [u8],
    deadline: Instant,
) -> Result<(), TransportError> {
    if Instant::now() >= deadline {
        return Err(TransportError::timeout());
    }
    stdout
        .read_exact(buf)
        .map_err(|_| TransportError::crashed())
}
