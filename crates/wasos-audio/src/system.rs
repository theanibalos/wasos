use crate::{AudioOutputSink, NullAudioSink};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, StreamConfig};
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use wasos_protocol::{AudioError, AudioFormat, AudioSampleFormat, AudioStreamId, SessionId};

const MAX_STREAM_QUEUE_SAMPLES: usize = 96_000;
const MAX_MIXER_STREAMS: usize = 32;

#[derive(Default)]
struct AudioMixer {
    streams: BTreeMap<(u64, u32), VecDeque<f32>>,
}

impl AudioMixer {
    #[allow(clippy::too_many_arguments)]
    fn push_pcm(
        &mut self,
        session: SessionId,
        stream: AudioStreamId,
        format: AudioFormat,
        pcm_bytes: &[u8],
        out_sample_rate: u32,
        out_channels: usize,
    ) -> Result<usize, AudioError> {
        let bps = format.sample_format.bytes_per_sample();
        let in_ch = format.channels as usize;
        let bpf = format.bytes_per_frame();
        if bpf == 0
            || in_ch == 0
            || format.sample_rate_hz == 0
            || out_sample_rate == 0
            || out_channels == 0
        {
            return Err(AudioError::InvalidFormat);
        }
        let in_frames = pcm_bytes.len() / bpf;
        if in_frames == 0 {
            return Ok(0);
        }

        let key = (session.0, stream.0);
        if !self.streams.contains_key(&key) && self.streams.len() >= MAX_MIXER_STREAMS {
            return Err(AudioError::QuotaExceeded);
        }
        let queue = self
            .streams
            .entry(key)
            .or_insert_with(|| VecDeque::with_capacity(4_096));

        let out_frames = if format.sample_rate_hz == out_sample_rate {
            in_frames
        } else {
            ((in_frames as u128 * out_sample_rate as u128) / format.sample_rate_hz as u128).max(1)
                as usize
        };

        for out_idx in 0..out_frames {
            let src_frame = if format.sample_rate_hz == out_sample_rate {
                out_idx
            } else {
                (((out_idx as u128) * (format.sample_rate_hz as u128)) / (out_sample_rate as u128))
                    .min((in_frames - 1) as u128) as usize
            };
            let base = src_frame * bpf;
            let (left, right) = if in_ch == 1 {
                let s = decode_sample(&pcm_bytes[base..base + bps], format.sample_format);
                (s, s)
            } else {
                let l = decode_sample(&pcm_bytes[base..base + bps], format.sample_format);
                let r = decode_sample(&pcm_bytes[base + bps..base + 2 * bps], format.sample_format);
                (l, r)
            };

            for ch in 0..out_channels {
                let sample = match (out_channels, ch) {
                    (1, _) => (left + right) * 0.5,
                    (_, 0) => left,
                    (_, 1) => right,
                    _ => 0.0,
                };
                if queue.len() >= MAX_STREAM_QUEUE_SAMPLES {
                    let _ = queue.pop_front();
                }
                queue.push_back(sample);
            }
        }

        Ok(in_frames * bpf)
    }

    fn mix_block_f32(&mut self, out: &mut [f32]) {
        out.fill(0.0);
        for q in self.streams.values_mut() {
            let take = q.len().min(out.len());
            if take == 0 {
                continue;
            }
            let (s1, s2) = q.as_slices();
            let n1 = s1.len().min(take);
            for (dst, src) in out[..n1].iter_mut().zip(&s1[..n1]) {
                *dst += *src;
            }
            let n2 = take - n1;
            if n2 > 0 {
                for (dst, src) in out[n1..take].iter_mut().zip(&s2[..n2]) {
                    *dst += *src;
                }
            }
            q.drain(..take);
        }
        for s in out.iter_mut() {
            *s = s.clamp(-1.0, 1.0);
        }
    }

    fn mix_into_f32(&mut self, data: &mut [f32]) {
        self.mix_block_f32(data);
    }

    fn mix_into_i16(&mut self, data: &mut [i16]) {
        let mut block = [0.0f32; 256];
        for chunk in data.chunks_mut(block.len()) {
            let buf = &mut block[..chunk.len()];
            self.mix_block_f32(buf);
            for (dst, &v) in chunk.iter_mut().zip(buf.iter()) {
                *dst = (v * i16::MAX as f32) as i16;
            }
        }
    }

    fn mix_into_u16(&mut self, data: &mut [u16]) {
        let mut block = [0.0f32; 256];
        for chunk in data.chunks_mut(block.len()) {
            let buf = &mut block[..chunk.len()];
            self.mix_block_f32(buf);
            for (dst, &v) in chunk.iter_mut().zip(buf.iter()) {
                *dst = ((v * 0.5 + 0.5) * u16::MAX as f32) as u16;
            }
        }
    }

    fn remove_stream(&mut self, session: SessionId, stream: AudioStreamId) {
        self.streams.remove(&(session.0, stream.0));
    }

    fn remove_session(&mut self, session: SessionId) {
        self.streams.retain(|(s, _), _| *s != session.0);
    }

    fn clear(&mut self) {
        self.streams.clear();
    }
}

/// Salida física multiplataforma basada en `cpal` (ALSA/PipeWire/Pulse, CoreAudio, WASAPI).
/// Ejecuta el `cpal::Stream` en un hilo dedicado para mantener `Send` en todas las plataformas.
pub struct SystemAudioSink {
    mixer: Arc<Mutex<AudioMixer>>,
    out_sample_rate: u32,
    out_channels: usize,
    stop_tx: Option<mpsc::SyncSender<()>>,
    worker: Option<JoinHandle<()>>,
}

impl SystemAudioSink {
    pub fn try_open() -> Result<Self, AudioError> {
        let mixer = Arc::new(Mutex::new(AudioMixer::default()));
        let mixer_bg = Arc::clone(&mixer);
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<(u32, usize), AudioError>>(1);
        let (stop_tx, stop_rx) = mpsc::sync_channel::<()>(1);

        let worker = std::thread::Builder::new()
            .name("wasos-audio-out".to_owned())
            .spawn(move || {
                let host = cpal::default_host();
                let Some(device) = host.default_output_device() else {
                    let _ = ready_tx.send(Err(AudioError::Unavailable));
                    return;
                };
                let Ok(supported) = device.default_output_config() else {
                    let _ = ready_tx.send(Err(AudioError::OutputFailed));
                    return;
                };
                let sample_format = supported.sample_format();
                let config: StreamConfig = supported.into();
                let out_sample_rate = config.sample_rate;
                let out_channels = config.channels as usize;
                if out_sample_rate == 0 || out_channels == 0 {
                    let _ = ready_tx.send(Err(AudioError::InvalidFormat));
                    return;
                }

                let stream_res = match sample_format {
                    SampleFormat::F32 => {
                        let m = Arc::clone(&mixer_bg);
                        device.build_output_stream(
                            config,
                            move |data: &mut [f32], _| {
                                if let Ok(mut guard) = m.lock() {
                                    guard.mix_into_f32(data);
                                } else {
                                    data.fill(0.0);
                                }
                            },
                            |_| {},
                            None,
                        )
                    }
                    SampleFormat::I16 => {
                        let m = Arc::clone(&mixer_bg);
                        device.build_output_stream(
                            config,
                            move |data: &mut [i16], _| {
                                if let Ok(mut guard) = m.lock() {
                                    guard.mix_into_i16(data);
                                } else {
                                    data.fill(0);
                                }
                            },
                            |_| {},
                            None,
                        )
                    }
                    SampleFormat::U16 => {
                        let m = Arc::clone(&mixer_bg);
                        device.build_output_stream(
                            config,
                            move |data: &mut [u16], _| {
                                if let Ok(mut guard) = m.lock() {
                                    guard.mix_into_u16(data);
                                } else {
                                    data.fill(u16::MAX / 2);
                                }
                            },
                            |_| {},
                            None,
                        )
                    }
                    _ => {
                        let _ = ready_tx.send(Err(AudioError::InvalidFormat));
                        return;
                    }
                };

                let Ok(stream) = stream_res else {
                    let _ = ready_tx.send(Err(AudioError::OutputFailed));
                    return;
                };
                if stream.play().is_err() {
                    let _ = ready_tx.send(Err(AudioError::OutputFailed));
                    return;
                }
                let _ = ready_tx.send(Ok((out_sample_rate, out_channels)));
                let _ = stop_rx.recv();
                drop(stream);
            })
            .map_err(|_| AudioError::OutputFailed)?;

        match ready_rx.recv() {
            Ok(Ok((out_sample_rate, out_channels))) => Ok(Self {
                mixer,
                out_sample_rate,
                out_channels,
                stop_tx: Some(stop_tx),
                worker: Some(worker),
            }),
            Ok(Err(err)) => {
                let _ = worker.join();
                Err(err)
            }
            Err(_) => {
                let _ = worker.join();
                Err(AudioError::OutputFailed)
            }
        }
    }

    pub fn open_or_null() -> Box<dyn AudioOutputSink> {
        match Self::try_open() {
            Ok(sink) => Box::new(sink),
            Err(_) => Box::new(NullAudioSink),
        }
    }
}

impl Drop for SystemAudioSink {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.mixer.lock() {
            guard.clear();
        }
        let _ = self.stop_tx.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn sanitize_f32(raw: f32) -> f32 {
    if raw.is_finite() {
        raw.clamp(-1.0, 1.0)
    } else {
        0.0
    }
}

fn decode_sample(bytes: &[u8], format: AudioSampleFormat) -> f32 {
    match format {
        AudioSampleFormat::PcmI16 => {
            let raw = i16::from_le_bytes([bytes[0], bytes[1]]);
            (raw as f32 / 32_768.0).clamp(-1.0, 1.0)
        }
        AudioSampleFormat::PcmF32 => {
            let raw = f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
            sanitize_f32(raw)
        }
    }
}

impl AudioOutputSink for SystemAudioSink {
    fn render_pcm(
        &mut self,
        session: SessionId,
        stream: AudioStreamId,
        format: AudioFormat,
        pcm_bytes: &[u8],
    ) -> Result<usize, AudioError> {
        let mut guard = self.mixer.lock().map_err(|_| AudioError::OutputFailed)?;
        guard.push_pcm(
            session,
            stream,
            format,
            pcm_bytes,
            self.out_sample_rate,
            self.out_channels,
        )
    }

    fn queued_frames(
        &self,
        session: SessionId,
        stream: AudioStreamId,
        format: AudioFormat,
    ) -> Option<u64> {
        let mixer = self.mixer.lock().ok()?;
        let samples = mixer
            .streams
            .get(&(session.0, stream.0))
            .map_or(0, VecDeque::len);
        Some(
            (samples / self.out_channels) as u64 * u64::from(format.sample_rate_hz)
                / u64::from(self.out_sample_rate),
        )
    }

    fn discard_queued(&mut self, session: Option<SessionId>) {
        if let Ok(mut mixer) = self.mixer.lock() {
            if let Some(owner) = session {
                mixer.remove_session(owner);
            } else {
                mixer.clear();
            }
        }
    }

    fn on_stream_closed(&mut self, session: SessionId, stream: AudioStreamId) {
        if let Ok(mut guard) = self.mixer.lock() {
            guard.remove_stream(session, stream);
        }
    }

    fn on_session_closed(&mut self, session: SessionId) {
        if let Ok(mut guard) = self.mixer.lock() {
            guard.remove_session(session);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concurrent_mixer_clock_and_mute_attack() {
        use wasos_protocol::{AudioBridge, AudioLimits};
        let mixer = Arc::new(Mutex::new(AudioMixer::default()));
        let sink = SystemAudioSink {
            mixer: mixer.clone(),
            out_sample_rate: 48_000,
            out_channels: 2,
            stop_tx: None,
            worker: None,
        };
        let mut audio =
            crate::AudioService::with_sink(AudioLimits::default(), Box::new(sink)).unwrap();
        let fmt = AudioFormat::new(48_000, 2, AudioSampleFormat::PcmI16).unwrap();
        let a = SessionId(1);
        let b = SessionId(2);
        let one = audio.open_stream(a, fmt, 16384).unwrap();
        let two = audio.open_stream(b, fmt, 16384).unwrap();
        for (s, id) in [(a, one), (b, two)] {
            audio.write_pcm(s, id, &[1; 8192]).unwrap();
        }
        audio.drain_elapsed(std::time::Duration::from_secs(5));
        assert_eq!(audio.clock_ms(a, one).unwrap(), 0);
        assert_eq!(mixer.lock().unwrap().streams[&(a.0, one.0)].len(), 1920);
        mixer.lock().unwrap().mix_into_f32(&mut [0.0; 960]);
        assert_eq!(audio.clock_ms(a, one).unwrap(), 10);
        audio.set_session_muted(a, true);
        assert!(!mixer.lock().unwrap().streams.contains_key(&(a.0, one.0)));
        assert_eq!(mixer.lock().unwrap().streams[&(b.0, two.0)].len(), 960);
        audio.set_global_muted(true);
        assert!(mixer.lock().unwrap().streams.is_empty());
    }

    fn f32_stereo_bytes(frames: &[(f32, f32)]) -> Vec<u8> {
        let mut out = Vec::with_capacity(frames.len() * 8);
        for &(l, r) in frames {
            out.extend_from_slice(&l.to_le_bytes());
            out.extend_from_slice(&r.to_le_bytes());
        }
        out
    }

    #[test]
    fn audio_mixer_concurrent_tabs_sum_and_clamp() {
        let mut mixer = AudioMixer::default();
        let fmt_48k = AudioFormat {
            sample_rate_hz: 48_000,
            channels: 2,
            sample_format: AudioSampleFormat::PcmF32,
        };
        let fmt_24k = AudioFormat {
            sample_rate_hz: 24_000,
            channels: 2,
            sample_format: AudioSampleFormat::PcmF32,
        };

        // Música (48 kHz) a +0.3 y juego (24 kHz) a +0.4 mezclados a 48 kHz estéreo.
        let s1 = f32_stereo_bytes(&[(0.3, 0.3); 4]);
        let s2 = f32_stereo_bytes(&[(0.4, 0.4); 2]);
        assert_eq!(
            mixer
                .push_pcm(SessionId(1), AudioStreamId(1), fmt_48k, &s1, 48_000, 2)
                .unwrap(),
            s1.len()
        );
        assert_eq!(
            mixer
                .push_pcm(SessionId(2), AudioStreamId(1), fmt_24k, &s2, 48_000, 2)
                .unwrap(),
            s2.len()
        );

        let mut out = [0.0f32; 8];
        mixer.mix_into_f32(&mut out);
        for sample in out {
            assert!(
                (sample - 0.7).abs() < 1e-5,
                "esperaba suma concurrente ~0.7, obtuve {sample}"
            );
        }

        // Saturación de suma (+0.8 + +0.8) debe hacer clamp exacto a +1.0.
        let hot = f32_stereo_bytes(&[(0.8, 0.8); 2]);
        mixer
            .push_pcm(SessionId(1), AudioStreamId(1), fmt_48k, &hot, 48_000, 2)
            .unwrap();
        mixer
            .push_pcm(SessionId(2), AudioStreamId(1), fmt_48k, &hot, 48_000, 2)
            .unwrap();
        let mut clamped = [0.0f32; 4];
        mixer.mix_into_f32(&mut clamped);
        assert_eq!(clamped, [1.0, 1.0, 1.0, 1.0]);
    }

    #[test]
    fn audio_mixer_session_isolation_and_quota_attack() {
        let mut mixer = AudioMixer::default();
        let fmt = AudioFormat {
            sample_rate_hz: 48_000,
            channels: 2,
            sample_format: AudioSampleFormat::PcmF32,
        };

        // Sesión sana (música) encola +0.25.
        let clean = f32_stereo_bytes(&[(0.25, 0.25); 16]);
        mixer
            .push_pcm(SessionId(10), AudioStreamId(1), fmt, &clean, 48_000, 2)
            .unwrap();

        // Sesión hostil inunda con NaN, Infinity y 100.0 por encima de MAX_STREAM_QUEUE_SAMPLES.
        let hostile_chunk = f32_stereo_bytes(&[(f32::NAN, f32::INFINITY), (100.0, -100.0)]);
        for _ in 0..(MAX_STREAM_QUEUE_SAMPLES / 4 + 16) {
            mixer
                .push_pcm(
                    SessionId(20),
                    AudioStreamId(1),
                    fmt,
                    &hostile_chunk,
                    48_000,
                    2,
                )
                .unwrap();
        }
        assert_eq!(
            mixer.streams.get(&(20, 1)).unwrap().len(),
            MAX_STREAM_QUEUE_SAMPLES
        );
        assert_eq!(mixer.streams.get(&(10, 1)).unwrap().len(), 32);

        // Al cerrar la sesión hostil, sus muestras desaparecen al instante y la sana sigue intacta.
        mixer.remove_session(SessionId(20));
        let mut out = [0.0f32; 8];
        mixer.mix_into_f32(&mut out);
        assert!(
            out.iter()
                .all(|&s| s.is_finite() && (s - 0.25).abs() < 1e-5)
        );

        // Llenar hasta MAX_MIXER_STREAMS y comprobar rechazo por cuota.
        let one = f32_stereo_bytes(&[(0.1, 0.1)]);
        for i in 0..(MAX_MIXER_STREAMS - 1) {
            mixer
                .push_pcm(
                    SessionId(100 + i as u64),
                    AudioStreamId(1),
                    fmt,
                    &one,
                    48_000,
                    2,
                )
                .unwrap();
        }
        assert_eq!(
            mixer.push_pcm(SessionId(999), AudioStreamId(1), fmt, &one, 48_000, 2),
            Err(AudioError::QuotaExceeded)
        );
    }
}
