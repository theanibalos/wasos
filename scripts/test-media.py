#!/usr/bin/env python3
"""Arnés de referencia A/V para MED00 (sin dependencias externas de Python).

Genera en un directorio temporal una muestra MP4 sintética H.264 + AAC de 3 s
a 1280x720@30fps y 48 kHz estéreo, además de variantes incompletas, y comprueba
las pistas, cantidades decodificadas (90 frames YUV420p y 144 000 muestras por
canal PCM f32le), finitud/energía de la señal de audio y variación de frames.

FFmpeg CLI se utiliza únicamente aquí como referencia externa; nunca forma parte
del ejecutable ni del runtime de WasOS.
"""

from __future__ import annotations

import array
from dataclasses import dataclass
import hashlib
import json
import math
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

WIDTH = 1280
HEIGHT = 720
FPS = 30
DURATION_S = 3
SAMPLE_RATE = 48_000
CHANNELS = 2
BYTES_PER_F32 = 4

EXPECTED_VIDEO_FRAMES = FPS * DURATION_S  # 90
YUV420P_FRAME_BYTES = WIDTH * HEIGHT * 3 // 2  # 1_382_400
EXPECTED_VIDEO_BYTES = EXPECTED_VIDEO_FRAMES * YUV420P_FRAME_BYTES  # 124_416_000

EXPECTED_AUDIO_SAMPLES_PER_CHANNEL = SAMPLE_RATE * DURATION_S  # 144_000
EXPECTED_AUDIO_BYTES = (
    EXPECTED_AUDIO_SAMPLES_PER_CHANNEL * CHANNELS * BYTES_PER_F32
)  # 1_152_000

# Presupuesto alineado con crates/wasos-protocol/src/media.rs (IS03).
IS03_MAX_FRAME_BYTES = 32 * 1024 * 1024


class ReferenceError(ValueError):
    """La muestra no cumple la referencia A/V de MED00."""


@dataclass(frozen=True)
class ReferenceReport:
    video_frames: int
    video_bytes: int
    audio_samples_per_channel: int
    audio_bytes: int
    audio_rms: float
    frame_hashes: tuple[str, str, str]
    ffmpeg_version: str


def _require_tools() -> tuple[str, str]:
    ffmpeg = shutil.which("ffmpeg")
    ffprobe = shutil.which("ffprobe")
    if not ffmpeg or not ffprobe:
        raise RuntimeError("Se requieren ffmpeg y ffprobe en PATH para MED00")
    return ffmpeg, ffprobe


def _run(cmd: list[str]) -> subprocess.CompletedProcess[str]:
    proc = subprocess.run(cmd, capture_output=True, text=True, check=False)
    if proc.returncode != 0:
        raise RuntimeError(
            f"Falló {' '.join(cmd)} (exit {proc.returncode}): {proc.stderr.strip()}"
        )
    return proc


def generate_reference_mp4(ffmpeg: str, out: Path, duration_s: int = DURATION_S) -> None:
    _run(
        [
            ffmpeg,
            "-y",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            f"testsrc2=size={WIDTH}x{HEIGHT}:rate={FPS}",
            "-f",
            "lavfi",
            "-i",
            f"sine=frequency=440:sample_rate={SAMPLE_RATE}",
            "-t",
            str(duration_s),
            "-c:v",
            "libx264",
            "-threads:v",
            "2",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-ac",
            str(CHANNELS),
            str(out),
        ]
    )


def generate_video_only_mp4(ffmpeg: str, out: Path, duration_s: int = DURATION_S) -> None:
    _run(
        [
            ffmpeg,
            "-y",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            f"testsrc2=size={WIDTH}x{HEIGHT}:rate={FPS}",
            "-t",
            str(duration_s),
            "-c:v",
            "libx264",
            "-threads:v",
            "2",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            str(out),
        ]
    )


def probe_streams(ffprobe: str, mp4_path: Path) -> list[dict[str, object]]:
    proc = _run(
        [
            ffprobe,
            "-v",
            "error",
            "-show_entries",
            "stream=codec_type,codec_name,width,height,pix_fmt,nb_frames,duration,sample_rate,channels",
            "-of",
            "json",
            str(mp4_path),
        ]
    )
    payload = json.loads(proc.stdout)
    streams = payload.get("streams", [])
    if not isinstance(streams, list):
        raise ReferenceError("salida JSON de ffprobe inválida")
    return streams


def validate_streams(streams: list[dict[str, object]]) -> None:
    videos = [s for s in streams if s.get("codec_type") == "video"]
    audios = [s for s in streams if s.get("codec_type") == "audio"]
    if len(videos) != 1:
        raise ReferenceError(f"se esperaba exactamente 1 pista de vídeo, hay {len(videos)}")
    if len(audios) != 1:
        raise ReferenceError(f"se esperaba exactamente 1 pista de audio, hay {len(audios)}")

    v = videos[0]
    if v.get("codec_name") != "h264":
        raise ReferenceError(f"códec de vídeo inesperado: {v.get('codec_name')!r}")
    if (v.get("width"), v.get("height")) != (WIDTH, HEIGHT):
        raise ReferenceError(
            f"resolución inesperada: {v.get('width')}x{v.get('height')}"
        )
    if v.get("pix_fmt") != "yuv420p":
        raise ReferenceError(f"formato de píxel inesperado: {v.get('pix_fmt')!r}")
    nb_frames_raw = v.get("nb_frames")
    if nb_frames_raw is None or int(str(nb_frames_raw)) != EXPECTED_VIDEO_FRAMES:
        raise ReferenceError(
            f"recuento de frames de vídeo inesperado: {nb_frames_raw!r} (esperado {EXPECTED_VIDEO_FRAMES})"
        )

    a = audios[0]
    if a.get("codec_name") != "aac":
        raise ReferenceError(f"códec de audio inesperado: {a.get('codec_name')!r}")
    if int(str(a.get("sample_rate", 0))) != SAMPLE_RATE:
        raise ReferenceError(f"frecuencia PCM inesperada: {a.get('sample_rate')!r}")
    if int(str(a.get("channels", 0))) != CHANNELS:
        raise ReferenceError(f"canales inesperados: {a.get('channels')!r}")


def validate_decoded_counts(video_bytes: int, audio_bytes: int) -> tuple[int, int]:
    if YUV420P_FRAME_BYTES > IS03_MAX_FRAME_BYTES:
        raise ReferenceError("un frame YUV420p excede el límite IS03 de 32 MiB")
    if video_bytes != EXPECTED_VIDEO_BYTES:
        raise ReferenceError(
            f"tamaño YUV420p inesperado: {video_bytes} B (esperado {EXPECTED_VIDEO_BYTES} B / {EXPECTED_VIDEO_FRAMES} frames)"
        )
    if audio_bytes != EXPECTED_AUDIO_BYTES:
        raise ReferenceError(
            f"tamaño PCM f32le inesperado: {audio_bytes} B (esperado {EXPECTED_AUDIO_BYTES} B / {EXPECTED_AUDIO_SAMPLES_PER_CHANNEL} muestras/canal)"
        )
    frames = video_bytes // YUV420P_FRAME_BYTES
    samples_per_ch = audio_bytes // (CHANNELS * BYTES_PER_F32)
    return frames, samples_per_ch


def validate_audio_pcm(pcm_bytes: bytes) -> float:
    if len(pcm_bytes) != EXPECTED_AUDIO_BYTES:
        raise ReferenceError(
            f"longitud PCM inesperada: {len(pcm_bytes)} B (esperado {EXPECTED_AUDIO_BYTES} B)"
        )
    samples = array.array("f")
    samples.frombytes(pcm_bytes)
    if not samples:
        raise ReferenceError("pista PCM vacía")
    acc = 0.0
    for s in samples:
        if not math.isfinite(s):
            raise ReferenceError("muestra PCM no finita (NaN/Inf)")
        acc += s * s
    rms = math.sqrt(acc / len(samples))
    if rms < 0.01:
        raise ReferenceError(f"señal PCM prácticamente silenciosa (RMS={rms:.6f})")
    return rms


def validate_video_motion(yuv_path: Path) -> tuple[str, str, str]:
    indices = (0, EXPECTED_VIDEO_FRAMES // 2, EXPECTED_VIDEO_FRAMES - 1)
    digests: list[str] = []
    with yuv_path.open("rb") as fh:
        for idx in indices:
            fh.seek(idx * YUV420P_FRAME_BYTES)
            frame = fh.read(YUV420P_FRAME_BYTES)
            if len(frame) != YUV420P_FRAME_BYTES:
                raise ReferenceError(f"frame {idx} truncado: {len(frame)} B")
            digests.append(hashlib.sha256(frame).hexdigest())
    if len(set(digests)) < 3:
        raise ReferenceError("los frames inicial, intermedio y final no muestran movimiento")
    return (digests[0], digests[1], digests[2])


def verify_reference_av(mp4_path: Path, work_dir: Path) -> ReferenceReport:
    ffmpeg, ffprobe = _require_tools()
    streams = probe_streams(ffprobe, mp4_path)
    validate_streams(streams)

    video_yuv = work_dir / "video.yuv"
    audio_pcm = work_dir / "audio.pcm"
    _run(
        [
            ffmpeg,
            "-y",
            "-v",
            "error",
            "-xerror",
            "-threads",
            "2",
            "-i",
            str(mp4_path),
            "-map",
            "0:v",
            "-pix_fmt",
            "yuv420p",
            "-f",
            "rawvideo",
            str(video_yuv),
            "-map",
            "0:a",
            "-c:a",
            "pcm_f32le",
            "-f",
            "f32le",
            str(audio_pcm),
        ]
    )

    video_bytes = video_yuv.stat().st_size
    audio_bytes = audio_pcm.stat().st_size
    frames, samples_per_ch = validate_decoded_counts(video_bytes, audio_bytes)
    rms = validate_audio_pcm(audio_pcm.read_bytes())
    hashes = validate_video_motion(video_yuv)
    ver_line = _run([ffmpeg, "-version"]).stdout.splitlines()[0]
    return ReferenceReport(
        video_frames=frames,
        video_bytes=video_bytes,
        audio_samples_per_channel=samples_per_ch,
        audio_bytes=audio_bytes,
        audio_rms=rms,
        frame_hashes=hashes,
        ffmpeg_version=ver_line,
    )


class MediaReferenceTests(unittest.TestCase):
    def media_reference_av(self) -> None:
        ffmpeg, _ = _require_tools()
        with tempfile.TemporaryDirectory(prefix="wasos-med00-") as tmp:
            work = Path(tmp)
            mp4 = work / "muestra.mp4"
            generate_reference_mp4(ffmpeg, mp4)
            report = verify_reference_av(mp4, work)

        self.assertEqual(report.video_frames, EXPECTED_VIDEO_FRAMES)
        self.assertEqual(report.video_bytes, EXPECTED_VIDEO_BYTES)
        self.assertEqual(
            report.audio_samples_per_channel, EXPECTED_AUDIO_SAMPLES_PER_CHANNEL
        )
        self.assertEqual(report.audio_bytes, EXPECTED_AUDIO_BYTES)
        self.assertGreater(report.audio_rms, 0.05)
        self.assertEqual(len(set(report.frame_hashes)), 3)

    def media_reference_incomplete(self) -> None:
        ffmpeg, _ = _require_tools()
        with tempfile.TemporaryDirectory(prefix="wasos-med00-bad-") as tmp:
            work = Path(tmp)

            no_audio = work / "sin_audio.mp4"
            generate_video_only_mp4(ffmpeg, no_audio)
            with self.assertRaisesRegex(ReferenceError, "pista de audio"):
                verify_reference_av(no_audio, work)

            short = work / "corta.mp4"
            generate_reference_mp4(ffmpeg, short, duration_s=2)
            with self.assertRaisesRegex(ReferenceError, "frames de vídeo"):
                verify_reference_av(short, work)

            with self.assertRaisesRegex(ReferenceError, "YUV420p"):
                validate_decoded_counts(
                    (EXPECTED_VIDEO_FRAMES - 1) * YUV420P_FRAME_BYTES,
                    EXPECTED_AUDIO_BYTES,
                )

            with self.assertRaisesRegex(ReferenceError, "PCM f32le"):
                validate_decoded_counts(
                    EXPECTED_VIDEO_BYTES,
                    (EXPECTED_AUDIO_SAMPLES_PER_CHANNEL - 1) * CHANNELS * BYTES_PER_F32,
                )

            silent_pcm = bytes(EXPECTED_AUDIO_BYTES)
            with self.assertRaisesRegex(ReferenceError, "silenciosa"):
                validate_audio_pcm(silent_pcm)

            nan_arr = array.array("f", [0.0] * (EXPECTED_AUDIO_SAMPLES_PER_CHANNEL * CHANNELS))
            nan_arr[0] = float("nan")
            with self.assertRaisesRegex(ReferenceError, "no finita"):
                validate_audio_pcm(nan_arr.tobytes())

            static_yuv = work / "static.yuv"
            static_yuv.write_bytes(bytes(EXPECTED_VIDEO_BYTES))
            with self.assertRaisesRegex(ReferenceError, "movimiento"):
                validate_video_motion(static_yuv)


def main() -> int:
    loader = unittest.TestLoader()
    loader.testMethodPrefix = "media_"
    suite = loader.loadTestsFromTestCase(MediaReferenceTests)
    runner = unittest.TextTestRunner(verbosity=2)
    result = runner.run(suite)
    return 0 if result.wasSuccessful() else 1


if __name__ == "__main__":
    raise SystemExit(main())
