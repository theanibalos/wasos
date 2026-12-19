use crate::{AudioOutputSink, NullAudioSink};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, StreamConfig};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use wasos_protocol::{AudioError, AudioFormat, AudioSampleFormat, AudioStreamId, SessionId};

const MAX_DEVICE_QUEUE_SAMPLES: usize = 96_000;

/// Salida física multiplataforma basada en `cpal` (ALSA/PipeWire/Pulse, CoreAudio, WASAPI).
/// Ejecuta el `cpal::Stream` en un hilo dedicado para mantener `Send` en todas las plataformas.
pub struct SystemAudioSink {
    queue: Arc<Mutex<VecDeque<f32>>>,
    out_sample_rate: u32,
    out_channels: usize,
    stop_tx: Option<mpsc::SyncSender<()>>,
    worker: Option<JoinHandle<()>>,
}

impl SystemAudioSink {
    pub fn try_open() -> Result<Self, AudioError> {
        let queue = Arc::new(Mutex::new(VecDeque::with_capacity(16_384)));
        let queue_bg = Arc::clone(&queue);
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
                        let q = Arc::clone(&queue_bg);
                        device.build_output_stream(
                            config,
                            move |data: &mut [f32], _| {
                                if let Ok(mut guard) = q.lock() {
                                    for sample in data.iter_mut() {
                                        *sample = guard.pop_front().unwrap_or(0.0);
                                    }
                                } else {
                                    data.fill(0.0);
                                }
                            },
                            |_| {},
                            None,
                        )
                    }
                    SampleFormat::I16 => {
                        let q = Arc::clone(&queue_bg);
                        device.build_output_stream(
                            config,
                            move |data: &mut [i16], _| {
                                if let Ok(mut guard) = q.lock() {
                                    for sample in data.iter_mut() {
                                        let v = guard.pop_front().unwrap_or(0.0).clamp(-1.0, 1.0);
                                        *sample = (v * i16::MAX as f32) as i16;
                                    }
                                } else {
                                    data.fill(0);
                                }
                            },
                            |_| {},
                            None,
                        )
                    }
                    SampleFormat::U16 => {
                        let q = Arc::clone(&queue_bg);
                        device.build_output_stream(
                            config,
                            move |data: &mut [u16], _| {
                                if let Ok(mut guard) = q.lock() {
                                    for sample in data.iter_mut() {
                                        let v = guard.pop_front().unwrap_or(0.0).clamp(-1.0, 1.0);
                                        *sample = ((v * 0.5 + 0.5) * u16::MAX as f32) as u16;
                                    }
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
                queue,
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
        if let Ok(mut guard) = self.queue.lock() {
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
        _session: SessionId,
        _stream: AudioStreamId,
        format: AudioFormat,
        pcm_bytes: &[u8],
    ) -> Result<usize, AudioError> {
        let bps = format.sample_format.bytes_per_sample();
        let in_ch = format.channels as usize;
        let bpf = format.bytes_per_frame();
        if bpf == 0 || in_ch == 0 || format.sample_rate_hz == 0 {
            return Err(AudioError::InvalidFormat);
        }
        let in_frames = pcm_bytes.len() / bpf;
        if in_frames == 0 {
            return Ok(0);
        }

        let mut guard = self.queue.lock().map_err(|_| AudioError::OutputFailed)?;
        let out_frames = if format.sample_rate_hz == self.out_sample_rate {
            in_frames
        } else {
            ((in_frames as u128 * self.out_sample_rate as u128) / format.sample_rate_hz as u128)
                .max(1) as usize
        };

        for out_idx in 0..out_frames {
            let src_frame = if format.sample_rate_hz == self.out_sample_rate {
                out_idx
            } else {
                (((out_idx as u128) * (format.sample_rate_hz as u128))
                    / (self.out_sample_rate as u128))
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

            for ch in 0..self.out_channels {
                let sample = match (self.out_channels, ch) {
                    (1, _) => (left + right) * 0.5,
                    (_, 0) => left,
                    (_, 1) => right,
                    _ => 0.0,
                };
                if guard.len() >= MAX_DEVICE_QUEUE_SAMPLES {
                    let _ = guard.pop_front();
                }
                guard.push_back(sample);
            }
        }

        Ok(in_frames * bpf)
    }

    fn on_session_closed(&mut self, _session: SessionId) {
        if let Ok(mut guard) = self.queue.lock() {
            guard.clear();
        }
    }
}
