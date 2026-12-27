//! Arnés externo de fuzzing y replay para WasOS (FZ01).
//!
//! No forma parte del workspace raíz ni de los binarios de producción.
//! Puede retirarse eliminando `scripts/fuzz/`, `scripts/run-fuzz.py`,
//! `scripts/test-fuzz.py` y `.github/workflows/fuzz.yml`.

use std::env;
use std::fs;
use std::io::Cursor;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use wasos_https::ws::{StreamWsConnection, compute_accept_key};
use wasos_protocol::{
    AbiLimits, AppRoute, AudioFormat, AudioSampleFormat, GpuBindEntryKind, GpuBufferUsage,
    GpuLimits, GpuTextureCommand, GpuTextureDesc, GpuTextureFormat, GpuVertexLayout,
    MEDIA_ABI_FRAME_META_BYTES, MEDIA_ABI_INFO_BYTES, MediaAbiFrameMeta, MediaAbiInfo,
    MediaAudioConfig, MediaAudioFrame, MediaBufferLease, MediaCodec, MediaContainerFormat,
    MediaDecoderId, MediaFrameLeaseId, MediaGeneration, MediaLimits, MediaPixelFormat,
    MediaPlaneLayout, MediaTimeBase, MediaTrackConfig, MediaTrackId, MediaTrackInfo,
    MediaTrackLimits, MediaVideoConfig, MediaVideoFrame, NavGeneration, NetUrl, ResourceManifest,
    SessionId, VerifiedOrigin, WsConnection, WsUrl, decode_gpu_commands,
};
use wasos_worker::ValidatedAbiModule;
use wasos_worker::abi_ipc::{ABI_IPC_HEADER_BYTES, AbiBridgeOutcome, AbiRpcFrame, AbiRpcHeader};

const ALL_TARGETS: &[&str] = &[
    "ipc",
    "abi",
    "manifest",
    "url",
    "ws",
    "mp4",
    "h264",
    "aac",
    "gpu_cmd",
    "wasi_lite",
];
const MAX_MUTATED_BYTES: usize = 64 * 1024;
const MAX_BOX_DEPTH: usize = 16;
const MAX_NAL_COUNT: usize = 512;

#[derive(Clone, Debug)]
struct Config {
    mode: String,
    target: String,
    corpus: PathBuf,
    input: Option<PathBuf>,
    iterations: usize,
    seed: u64,
    max_seconds: u64,
    artifacts: PathBuf,
    report: Option<PathBuf>,
    synthetic_fault_token: Option<String>,
}

#[derive(Clone, Debug)]
struct CrashArtifact {
    target: String,
    seed: u64,
    original_len: usize,
    minimized_len: usize,
    sha256: String,
    error: String,
    artifact_dir: PathBuf,
    replay_command: String,
}

#[derive(Clone, Debug)]
struct TargetSummary {
    seeds_replayed: usize,
    iterations_run: usize,
    failures: usize,
    crashes: Vec<CrashArtifact>,
}

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        let init = if seed == 0 {
            0x9E37_79B9_7F4A_7C15
        } else {
            seed
        };
        Self(init)
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn gen_range(&mut self, upper: usize) -> usize {
        if upper == 0 {
            0
        } else {
            (self.next_u64() as usize) % upper
        }
    }
}

fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = Vec::with_capacity(data.len() + 72);
    msg.extend_from_slice(data);
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0x00);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (i, word) in chunk.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) =
            (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]);
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut out = String::with_capacity(64);
    for word in h {
        out.push_str(&format!("{word:08x}"));
    }
    out
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

fn read_u32_le(data: &[u8], off: usize) -> Option<u32> {
    let slice = data.get(off..off.checked_add(4)?)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_u32_be(data: &[u8], off: usize) -> Option<u32> {
    let slice = data.get(off..off.checked_add(4)?)?;
    Some(u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_u64_be(data: &[u8], off: usize) -> Option<u64> {
    let slice = data.get(off..off.checked_add(8)?)?;
    Some(u64::from_be_bytes([
        slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
    ]))
}

fn fuzz_ipc(data: &[u8]) {
    if data.len() >= ABI_IPC_HEADER_BYTES {
        let mut hdr = [0u8; ABI_IPC_HEADER_BYTES];
        hdr.copy_from_slice(&data[..ABI_IPC_HEADER_BYTES]);
        let _ = AbiRpcHeader::decode(&hdr);
    }
    let _ = AbiRpcFrame::decode(data);
    let _ = AbiRpcFrame::read_from(&mut Cursor::new(data));
    let _ = AbiBridgeOutcome::decode_reply_payload(data);
}

fn fuzz_abi(data: &[u8]) {
    let _ = ValidatedAbiModule::parse(data);
}

fn fuzz_gpu_cmd(data: &[u8]) {
    let default_limits = GpuLimits::default();
    let heavy_limits = GpuLimits::heavy_app_profile();
    let _ = decode_gpu_commands(data, &default_limits);
    let _ = decode_gpu_commands(data, &heavy_limits);
    let _ = GpuTextureCommand::decode(data, &default_limits);
    if data.len() >= 12 {
        let w = read_u32_le(data, 0).unwrap_or(0);
        let h = read_u32_le(data, 4).unwrap_or(0);
        let fmt_raw = read_u32_le(data, 8).unwrap_or(0);
        let _ = GpuBufferUsage::from_u32(fmt_raw);
        let _ = GpuBindEntryKind::from_u32(fmt_raw);
        let _ = GpuVertexLayout::from_u32(fmt_raw);
        if let Some(format) = GpuTextureFormat::from_u32(fmt_raw) {
            let desc = GpuTextureDesc {
                width: w,
                height: h,
                format,
            };
            let _ = desc.vram_bytes(&default_limits, 0, 0);
        }
    }
}

fn fuzz_wasi_lite(data: &[u8]) {
    let off = AbiLimits::default().with_wasi_lite(false);
    let on = AbiLimits::default().with_wasi_lite(true);
    let _ = ValidatedAbiModule::parse_with_limits(data, &off);
    let _ = ValidatedAbiModule::parse_with_limits(data, &on);
}

fn fuzz_manifest(data: &[u8]) {
    let origin = VerifiedOrigin::https("example.com", None).expect("origin válido");
    let _ = ResourceManifest::parse(data, origin, NavGeneration(1));
}

fn fuzz_url(data: &[u8]) {
    if let Ok(s) = std::str::from_utf8(data) {
        let _ = NetUrl::parse_https(s);
        let _ = NetUrl::parse_https_or_loopback_http(s);
        let _ = WsUrl::parse(s);
        let _ = AppRoute::parse(s);
        let _ = VerifiedOrigin::https(s, None);
        let _ = VerifiedOrigin::http_loopback(s, None);
        let _ = VerifiedOrigin::local(s);
    }
}

fn fuzz_ws(data: &[u8]) {
    let mut conn = StreamWsConnection::new(Cursor::new(Vec::<u8>::new()), data.to_vec(), 64 * 1024);
    let _ = conn.recv_message(64 * 1024);
    if let Ok(s) = std::str::from_utf8(data) {
        let _ = compute_accept_key(s);
    }
}

fn walk_mp4_boxes(data: &[u8], depth: usize) {
    if depth >= MAX_BOX_DEPTH {
        return;
    }
    let limits = MediaLimits::default();
    let track_limits = MediaTrackLimits::default();
    let mut off = 0usize;
    let mut seen = 0usize;
    while off.checked_add(8).is_some_and(|end| end <= data.len()) && seen < 64 {
        seen += 1;
        let Some(size32) = read_u32_be(data, off) else {
            break;
        };
        let box_type = &data[off + 4..off + 8];
        let (box_len, header_len) = match size32 {
            0 => (data.len() - off, 8usize),
            1 => {
                let Some(ext) = read_u64_be(data, off + 8) else {
                    break;
                };
                let Ok(len) = usize::try_from(ext) else {
                    break;
                };
                if len < 16 {
                    break;
                }
                (len, 16usize)
            }
            n => {
                let len = n as usize;
                if len < 8 {
                    break;
                }
                (len, 8usize)
            }
        };
        let Some(end) = off.checked_add(box_len) else {
            break;
        };
        if end > data.len() {
            break;
        }
        let body = &data[off + header_len..end];
        if matches!(box_type, b"moov" | b"trak" | b"mdia" | b"minf" | b"stbl") {
            walk_mp4_boxes(body, depth + 1);
        } else if box_type == b"tkhd" && body.len() >= 16 {
            let track_id = read_u32_be(body, 12).unwrap_or(0);
            let width = read_u32_be(body, body.len().saturating_sub(8)).unwrap_or(0);
            let height = read_u32_be(body, body.len().saturating_sub(4)).unwrap_or(0);
            let _ = limits.validate_frame_bytes(width, height, MediaPixelFormat::Yuv420p);
            if let Ok(tb) = MediaTimeBase::new(1, 90_000)
                && let Ok(vcfg) = MediaVideoConfig::new(
                    MediaCodec::H264,
                    width,
                    height,
                    MediaPixelFormat::Yuv420p,
                    tb,
                    0,
                    &limits,
                    &track_limits,
                )
            {
                let _ = MediaTrackInfo::new(
                    MediaTrackId(track_id),
                    MediaContainerFormat::Mp4,
                    None,
                    MediaTrackConfig::Video(vcfg),
                );
            }
        }
        off = end;
    }
}

fn fuzz_mp4(data: &[u8]) {
    if data.len() >= MEDIA_ABI_INFO_BYTES {
        let mut buf = [0u8; MEDIA_ABI_INFO_BYTES];
        buf.copy_from_slice(&data[..MEDIA_ABI_INFO_BYTES]);
        let _ = MediaAbiInfo::decode(&buf);
    }
    if data.len() >= MEDIA_ABI_FRAME_META_BYTES {
        let mut buf = [0u8; MEDIA_ABI_FRAME_META_BYTES];
        buf.copy_from_slice(&data[..MEDIA_ABI_FRAME_META_BYTES]);
        let _ = MediaAbiFrameMeta::decode(&buf);
    }
    walk_mp4_boxes(data, 0);
}

fn fuzz_h264(data: &[u8]) {
    let limits = MediaLimits::default();
    let track_limits = MediaTrackLimits::default();
    let width = read_u32_le(data, 0).unwrap_or(0);
    let height = read_u32_le(data, 4).unwrap_or(0);
    let tb_num = read_u32_le(data, 8).unwrap_or(0);
    let tb_den = read_u32_le(data, 12).unwrap_or(0);
    let extra_len = read_u32_le(data, 16).unwrap_or(0) as usize;
    let y_off = read_u32_le(data, 20).unwrap_or(0) as usize;
    let u_off = read_u32_le(data, 24).unwrap_or(0) as usize;
    let v_off = read_u32_le(data, 28).unwrap_or(0) as usize;

    if let Ok(tb) = MediaTimeBase::new(tb_num, tb_den) {
        let _ = MediaVideoConfig::new(
            MediaCodec::H264,
            width,
            height,
            MediaPixelFormat::Yuv420p,
            tb,
            extra_len,
            &limits,
            &track_limits,
        );
        let _ = tb.ticks_to_ms(extra_len as u64);
        let _ = tb.ms_to_ticks(extra_len as u64);
    }

    if let (Ok(y), Ok(u), Ok(v), Ok(lease)) = (
        MediaPlaneLayout::new(y_off, width as usize, width as usize, height),
        MediaPlaneLayout::new(
            u_off,
            (width / 2) as usize,
            (width / 2) as usize,
            height / 2,
        ),
        MediaPlaneLayout::new(
            v_off,
            (width / 2) as usize,
            (width / 2) as usize,
            height / 2,
        ),
        MediaBufferLease::new(
            MediaFrameLeaseId(1),
            SessionId(1),
            MediaDecoderId(1),
            MediaGeneration(1),
            MediaTrackId(1),
            data.len().max(1),
        ),
    ) {
        let _ = MediaVideoFrame::new(
            lease,
            MediaPixelFormat::Yuv420p,
            width,
            height,
            0,
            0,
            0,
            3,
            [y, u, v],
            &limits,
        );
    }

    // Escaneo acotado de start codes Annex-B (0x000001 / 0x00000001).
    let mut nals = 0usize;
    let mut i = 0usize;
    while i + 3 < data.len() && nals < MAX_NAL_COUNT {
        if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            nals += 1;
            let _nal_type = data[i + 3] & 0x1f;
            i += 3;
        } else if i + 4 < data.len()
            && data[i] == 0
            && data[i + 1] == 0
            && data[i + 2] == 0
            && data[i + 3] == 1
        {
            nals += 1;
            let _nal_type = data[i + 4] & 0x1f;
            i += 4;
        } else {
            i += 1;
        }
    }

    // Escaneo acotado AVCC (prefijo de longitud u32 BE).
    let mut avcc_off = 0usize;
    let mut avcc_nals = 0usize;
    while avcc_off + 4 <= data.len() && avcc_nals < MAX_NAL_COUNT {
        let Some(len) = read_u32_be(data, avcc_off) else {
            break;
        };
        let len = len as usize;
        if len == 0 {
            break;
        }
        let Some(end) = avcc_off.checked_add(4).and_then(|s| s.checked_add(len)) else {
            break;
        };
        if end > data.len() {
            break;
        }
        avcc_nals += 1;
        avcc_off = end;
    }
}

fn fuzz_aac(data: &[u8]) {
    let limits = MediaLimits::default();
    let track_limits = MediaTrackLimits::default();
    let sample_rate = read_u32_le(data, 0).unwrap_or(0);
    let channels = data.get(4).copied().unwrap_or(0);
    let tb_num = read_u32_le(data, 8).unwrap_or(0);
    let tb_den = read_u32_le(data, 12).unwrap_or(0);
    let extra_len = read_u32_le(data, 16).unwrap_or(0) as usize;
    let frames = read_u32_le(data, 20).unwrap_or(0);

    if let (Ok(fmt), Ok(tb)) = (
        AudioFormat::new(sample_rate, channels, AudioSampleFormat::PcmF32),
        MediaTimeBase::new(tb_num, tb_den),
    ) {
        let _ = MediaAudioConfig::new(MediaCodec::Aac, fmt, tb, extra_len, &track_limits);
        if let Ok(lease) = MediaBufferLease::new(
            MediaFrameLeaseId(1),
            SessionId(1),
            MediaDecoderId(1),
            MediaGeneration(1),
            MediaTrackId(1),
            data.len().max(1),
        ) {
            let _ = MediaAudioFrame::new(lease, fmt, frames, 0, data.len(), 0, 0, 0, &limits);
        }
    }

    // Validación de finitud de muestras PCM f32le.
    for chunk in data.chunks_exact(4) {
        let sample = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        let _ = sample.is_finite();
    }

    // Escaneo acotado de cabeceras ADTS (syncword 0xFFF).
    let mut off = 0usize;
    let mut adts_frames = 0usize;
    while off + 7 <= data.len() && adts_frames < MAX_NAL_COUNT {
        if data[off] == 0xFF && (data[off + 1] & 0xF0) == 0xF0 {
            let frame_len = (((data[off + 3] & 0x03) as usize) << 11)
                | ((data[off + 4] as usize) << 3)
                | (((data[off + 5] & 0xE0) as usize) >> 5);
            adts_frames += 1;
            if frame_len >= 7 && off.checked_add(frame_len).is_some_and(|e| e <= data.len()) {
                off += frame_len;
                continue;
            }
        }
        off += 1;
    }
}

fn run_target(
    target: &str,
    data: &[u8],
    synthetic_fault_token: Option<&str>,
) -> Result<(), String> {
    let result = catch_unwind(AssertUnwindSafe(|| {
        if let Some(tok) = synthetic_fault_token
            && !tok.is_empty()
            && data.windows(tok.len()).any(|w| w == tok.as_bytes())
        {
            panic!("synthetic fault triggered: {tok}");
        }
        match target {
            "ipc" => fuzz_ipc(data),
            "abi" => fuzz_abi(data),
            "manifest" => fuzz_manifest(data),
            "url" => fuzz_url(data),
            "ws" => fuzz_ws(data),
            "mp4" => fuzz_mp4(data),
            "h264" => fuzz_h264(data),
            "aac" => fuzz_aac(data),
            "gpu_cmd" => fuzz_gpu_cmd(data),
            "wasi_lite" => fuzz_wasi_lite(data),
            other => panic!("unknown target: {other}"),
        }
    }));

    match result {
        Ok(()) => Ok(()),
        Err(payload) => {
            let msg = if let Some(s) = payload.downcast_ref::<&str>() {
                (*s).to_string()
            } else if let Some(s) = payload.downcast_ref::<String>() {
                s.clone()
            } else {
                "panic sin mensaje".to_string()
            };
            Err(msg)
        }
    }
}

fn mutate_bytes(input: &[u8], donor: &[u8], rng: &mut Rng) -> Vec<u8> {
    let mut out = input.to_vec();
    let ops = 1 + rng.gen_range(4);
    for _ in 0..ops {
        match rng.gen_range(7) {
            0 if !out.is_empty() => {
                // Bit flip
                let idx = rng.gen_range(out.len());
                let bit = rng.gen_range(8);
                out[idx] ^= 1u8 << bit;
            }
            1 if !out.is_empty() => {
                // Byte flip
                let idx = rng.gen_range(out.len());
                out[idx] = (rng.next_u64() & 0xFF) as u8;
            }
            2 if out.len() < MAX_MUTATED_BYTES => {
                // Insert byte
                let idx = rng.gen_range(out.len() + 1);
                out.insert(idx, (rng.next_u64() & 0xFF) as u8);
            }
            3 if !out.is_empty() => {
                // Delete byte
                let idx = rng.gen_range(out.len());
                out.remove(idx);
            }
            4 if out.len() >= 4 => {
                // Interesting u32 overwrite
                const INTERESTING: [u32; 6] =
                    [0, 1, 0x7FFF_FFFF, 0x8000_0000, 0xFFFF_FFFE, 0xFFFF_FFFF];
                let idx = rng.gen_range(out.len() - 3);
                let val = INTERESTING[rng.gen_range(INTERESTING.len())];
                let bytes = if rng.next_u64() & 1 == 0 {
                    val.to_le_bytes()
                } else {
                    val.to_be_bytes()
                };
                out[idx..idx + 4].copy_from_slice(&bytes);
            }
            5 if out.len() > 1 => {
                // Truncate
                let new_len = 1 + rng.gen_range(out.len() - 1);
                out.truncate(new_len);
            }
            6 if !donor.is_empty() && out.len() < MAX_MUTATED_BYTES => {
                // Splice with donor seed
                let start = rng.gen_range(donor.len());
                let max_take = (donor.len() - start)
                    .min(MAX_MUTATED_BYTES - out.len())
                    .min(64);
                let take = 1 + rng.gen_range(max_take);
                out.extend_from_slice(&donor[start..start + take]);
            }
            _ => {}
        }
    }
    if out.len() > MAX_MUTATED_BYTES {
        out.truncate(MAX_MUTATED_BYTES);
    }
    out
}

fn minimize_input(target: &str, original: &[u8], synthetic_fault_token: Option<&str>) -> Vec<u8> {
    let mut best = original.to_vec();

    // Fase 1: eliminación binaria de bloques.
    let mut chunk = best.len() / 2;
    while chunk >= 1 {
        let mut idx = 0usize;
        while idx < best.len() && best.len() > 1 {
            let end = (idx + chunk).min(best.len());
            if end - idx == best.len() {
                break;
            }
            let mut candidate = Vec::with_capacity(best.len() - (end - idx));
            candidate.extend_from_slice(&best[..idx]);
            candidate.extend_from_slice(&best[end..]);
            if run_target(target, &candidate, synthetic_fault_token).is_err() {
                best = candidate;
            } else {
                idx += chunk;
            }
        }
        chunk /= 2;
    }

    // Fase 2: recorte adicional de prefijo y sufijo.
    while best.len() > 1 {
        let candidate = &best[1..];
        if run_target(target, candidate, synthetic_fault_token).is_err() {
            best = candidate.to_vec();
        } else {
            break;
        }
    }
    while best.len() > 1 {
        let candidate = &best[..best.len() - 1];
        if run_target(target, candidate, synthetic_fault_token).is_err() {
            best = candidate.to_vec();
        } else {
            break;
        }
    }

    best
}

fn write_crash_artifact(
    cfg: &Config,
    target: &str,
    original: &[u8],
    error: &str,
) -> Result<CrashArtifact, String> {
    let minimized = minimize_input(target, original, cfg.synthetic_fault_token.as_deref());
    let digest = sha256_hex(&minimized);
    let short_digest = &digest[..12];
    let artifact_dir = cfg.artifacts.join(format!("{target}-crash-{short_digest}"));
    fs::create_dir_all(&artifact_dir)
        .map_err(|e| format!("no se pudo crear {}: {e}", artifact_dir.display()))?;
    let input_path = artifact_dir.join("input.bin");
    fs::write(&input_path, &minimized)
        .map_err(|e| format!("no se pudo escribir {}: {e}", input_path.display()))?;

    let mut replay_command = format!(
        "python3 scripts/run-fuzz.py --mode replay-file --target {target} --input {}",
        input_path.display()
    );
    if let Some(tok) = &cfg.synthetic_fault_token {
        replay_command.push_str(&format!(" --synthetic-fault-token {tok}"));
    }

    let repro_json = format!(
        "{{\n  \"target\": \"{}\",\n  \"seed\": {},\n  \"original_len\": {},\n  \"minimized_len\": {},\n  \"sha256\": \"{}\",\n  \"error\": \"{}\",\n  \"replay_command\": \"{}\"\n}}\n",
        json_escape(target),
        cfg.seed,
        original.len(),
        minimized.len(),
        digest,
        json_escape(error),
        json_escape(&replay_command),
    );
    let repro_path = artifact_dir.join("repro.json");
    fs::write(&repro_path, repro_json)
        .map_err(|e| format!("no se pudo escribir {}: {e}", repro_path.display()))?;

    Ok(CrashArtifact {
        target: target.to_string(),
        seed: cfg.seed,
        original_len: original.len(),
        minimized_len: minimized.len(),
        sha256: digest,
        error: error.to_string(),
        artifact_dir,
        replay_command,
    })
}

fn load_seeds(corpus_dir: &Path, target: &str) -> Result<Vec<(PathBuf, Vec<u8>)>, String> {
    let tdir = corpus_dir.join(target);
    let entries = fs::read_dir(&tdir)
        .map_err(|e| format!("no se pudo leer corpus {}: {e}", tdir.display()))?;
    let mut paths = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| format!("error leyendo entrada de corpus: {e}"))?;
        let p = entry.path();
        if p.is_file() {
            paths.push(p);
        }
    }
    paths.sort();
    let mut out = Vec::with_capacity(paths.len());
    for p in paths {
        let bytes = fs::read(&p).map_err(|e| format!("no se pudo leer {}: {e}", p.display()))?;
        out.push((p, bytes));
    }
    Ok(out)
}

fn write_report(
    path: &Path,
    mode: &str,
    seed: u64,
    summaries: &[(String, TargetSummary)],
) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|e| format!("no se pudo crear directorio de informe: {e}"))?;
    }
    let total_failures: usize = summaries.iter().map(|(_, s)| s.failures).sum();
    let status = if total_failures == 0 { "OK" } else { "FAILED" };
    let mut out = String::new();
    out.push_str("{\n");
    out.push_str(&format!("  \"status\": \"{status}\",\n"));
    out.push_str(&format!("  \"mode\": \"{}\",\n", json_escape(mode)));
    out.push_str(&format!("  \"seed\": {seed},\n"));
    out.push_str(&format!("  \"failures\": {total_failures},\n"));
    out.push_str("  \"targets\": {\n");
    for (i, (name, s)) in summaries.iter().enumerate() {
        let comma = if i + 1 < summaries.len() { "," } else { "" };
        out.push_str(&format!("    \"{}\": {{\n", json_escape(name)));
        out.push_str(&format!(
            "      \"seeds_replayed\": {},\n",
            s.seeds_replayed
        ));
        out.push_str(&format!(
            "      \"iterations_run\": {},\n",
            s.iterations_run
        ));
        out.push_str(&format!("      \"failures\": {},\n", s.failures));
        out.push_str("      \"crashes\": [");
        for (j, c) in s.crashes.iter().enumerate() {
            let ccomma = if j + 1 < s.crashes.len() { "," } else { "" };
            out.push_str(&format!(
                "\n        {{\"target\": \"{}\", \"seed\": {}, \"original_len\": {}, \"minimized_len\": {}, \"sha256\": \"{}\", \"error\": \"{}\", \"artifact_dir\": \"{}\", \"replay_command\": \"{}\"}}{ccomma}",
                json_escape(&c.target),
                c.seed,
                c.original_len,
                c.minimized_len,
                c.sha256,
                json_escape(&c.error),
                json_escape(&c.artifact_dir.display().to_string()),
                json_escape(&c.replay_command),
            ));
        }
        if !s.crashes.is_empty() {
            out.push_str("\n      ");
        }
        out.push_str("]\n");
        out.push_str(&format!("    }}{comma}\n"));
    }
    out.push_str("  }\n");
    out.push_str("}\n");
    fs::write(path, out).map_err(|e| format!("no se pudo escribir informe {}: {e}", path.display()))
}

fn parse_args() -> Result<Config, String> {
    let mut args = env::args().skip(1);
    let mode = args
        .next()
        .ok_or_else(|| "falta subcomando (replay|fuzz|replay-file)".to_string())?;
    let mut cfg = Config {
        mode,
        target: "all".to_string(),
        corpus: PathBuf::from("scripts/fuzz/corpus"),
        input: None,
        iterations: 128,
        seed: 1,
        max_seconds: 30,
        artifacts: PathBuf::from("target/fuzz-artifacts"),
        report: None,
        synthetic_fault_token: None,
    };

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--target" => cfg.target = args.next().ok_or("falta valor para --target")?,
            "--corpus" => {
                cfg.corpus = PathBuf::from(args.next().ok_or("falta valor para --corpus")?)
            }
            "--input" => {
                cfg.input = Some(PathBuf::from(
                    args.next().ok_or("falta valor para --input")?,
                ))
            }
            "--iterations" => {
                cfg.iterations = args
                    .next()
                    .ok_or("falta valor para --iterations")?
                    .parse()
                    .map_err(|_| "--iterations inválido")?;
            }
            "--seed" => {
                cfg.seed = args
                    .next()
                    .ok_or("falta valor para --seed")?
                    .parse()
                    .map_err(|_| "--seed inválido")?;
            }
            "--max-seconds" => {
                cfg.max_seconds = args
                    .next()
                    .ok_or("falta valor para --max-seconds")?
                    .parse()
                    .map_err(|_| "--max-seconds inválido")?;
            }
            "--artifacts" => {
                cfg.artifacts = PathBuf::from(args.next().ok_or("falta valor para --artifacts")?);
            }
            "--report" => {
                cfg.report = Some(PathBuf::from(
                    args.next().ok_or("falta valor para --report")?,
                ));
            }
            "--synthetic-fault-token" => {
                cfg.synthetic_fault_token = Some(
                    args.next()
                        .ok_or("falta valor para --synthetic-fault-token")?,
                );
            }
            other => return Err(format!("argumento desconocido: {other}")),
        }
    }
    Ok(cfg)
}

fn selected_targets(raw: &str) -> Result<Vec<&'static str>, String> {
    if raw == "all" {
        return Ok(ALL_TARGETS.to_vec());
    }
    for &t in ALL_TARGETS {
        if t == raw {
            return Ok(vec![t]);
        }
    }
    Err(format!("objetivo desconocido: {raw}"))
}

fn main() -> ExitCode {
    let cfg = match parse_args() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(2);
        }
    };

    if cfg.mode == "replay-file" {
        let Some(input_path) = &cfg.input else {
            eprintln!("error: replay-file requiere --input");
            return ExitCode::from(2);
        };
        let target = match selected_targets(&cfg.target) {
            Ok(ts) if ts.len() == 1 => ts[0],
            _ => {
                eprintln!("error: replay-file requiere un único --target válido");
                return ExitCode::from(2);
            }
        };
        let data = match fs::read(input_path) {
            Ok(d) => d,
            Err(e) => {
                eprintln!("error leyendo {}: {e}", input_path.display());
                return ExitCode::from(2);
            }
        };
        return match run_target(target, &data, cfg.synthetic_fault_token.as_deref()) {
            Ok(()) => {
                println!("OK replay-file target={target} bytes={}", data.len());
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!(
                    "CRASH replay-file target={target} bytes={}: {err}",
                    data.len()
                );
                ExitCode::from(1)
            }
        };
    }

    let targets = match selected_targets(&cfg.target) {
        Ok(ts) => ts,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(2);
        }
    };

    let deadline = Instant::now() + Duration::from_secs(cfg.max_seconds.max(1));
    let mut summaries = Vec::with_capacity(targets.len());
    let mut total_failures = 0usize;

    for (ti, &target) in targets.iter().enumerate() {
        let seeds = match load_seeds(&cfg.corpus, target) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("error: {e}");
                return ExitCode::from(2);
            }
        };
        let mut summary = TargetSummary {
            seeds_replayed: 0,
            iterations_run: 0,
            failures: 0,
            crashes: Vec::new(),
        };

        // 1. Replay determinista de todas las semillas.
        for (_path, bytes) in &seeds {
            summary.seeds_replayed += 1;
            if let Err(err) = run_target(target, bytes, cfg.synthetic_fault_token.as_deref()) {
                match write_crash_artifact(&cfg, target, bytes, &err) {
                    Ok(artifact) => {
                        summary.failures += 1;
                        summary.crashes.push(artifact);
                    }
                    Err(ae) => {
                        eprintln!("error escribiendo artefacto: {ae}");
                        return ExitCode::from(2);
                    }
                }
                break;
            }
        }

        // 2. Mutaciones acotadas en modo fuzz.
        if cfg.mode == "fuzz" && summary.failures == 0 && !seeds.is_empty() {
            let mut rng = Rng::new(cfg.seed.wrapping_add((ti as u64).wrapping_mul(0x9E37_79B9)));
            for _ in 0..cfg.iterations {
                if Instant::now() >= deadline {
                    break;
                }
                let (_, base) = &seeds[rng.gen_range(seeds.len())];
                let (_, donor) = &seeds[rng.gen_range(seeds.len())];
                let candidate = mutate_bytes(base, donor, &mut rng);
                summary.iterations_run += 1;
                if let Err(err) =
                    run_target(target, &candidate, cfg.synthetic_fault_token.as_deref())
                {
                    match write_crash_artifact(&cfg, target, &candidate, &err) {
                        Ok(artifact) => {
                            summary.failures += 1;
                            summary.crashes.push(artifact);
                        }
                        Err(ae) => {
                            eprintln!("error escribiendo artefacto: {ae}");
                            return ExitCode::from(2);
                        }
                    }
                    break;
                }
            }
        }

        total_failures += summary.failures;
        summaries.push((target.to_string(), summary));
    }

    if let Some(report_path) = &cfg.report
        && let Err(e) = write_report(report_path, &cfg.mode, cfg.seed, &summaries)
    {
        eprintln!("error: {e}");
        return ExitCode::from(2);
    }

    for (name, s) in &summaries {
        println!(
            "target={name} seeds={} iterations={} failures={}",
            s.seeds_replayed, s.iterations_run, s.failures
        );
    }

    if total_failures == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}
