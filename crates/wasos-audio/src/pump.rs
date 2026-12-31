//! Hilo compartido de vaciado PCM para `AudioService`.

use crate::AudioService;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};
use wasos_protocol::AudioError;

const PUMP_INTERVAL: Duration = Duration::from_millis(5);

struct RunningPump {
    stop: mpsc::SyncSender<()>,
    task: thread::JoinHandle<()>,
}

/// Bomba compartida que drena el audio PCM cada 5 ms mientras existan flujos activos.
#[derive(Default)]
pub struct AudioPump {
    inner: Option<RunningPump>,
}

impl AudioPump {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_running(&self) -> bool {
        self.inner.is_some()
    }

    pub fn start(&mut self, service: Arc<Mutex<AudioService>>) -> Result<(), AudioError> {
        if self.inner.is_some() {
            return Ok(());
        }
        let (stop, rx) = mpsc::sync_channel(1);
        let task = thread::Builder::new()
            .name("wasos-pcm".into())
            .spawn(move || {
                let mut last = Instant::now();
                while let Err(mpsc::RecvTimeoutError::Timeout) = rx.recv_timeout(PUMP_INTERVAL) {
                    let mut audio = service.lock().unwrap_or_else(|e| e.into_inner());
                    let now = Instant::now();
                    audio.drain_elapsed(now.duration_since(last));
                    last = now;
                }
            })
            .map_err(|_| AudioError::Unavailable)?;
        self.inner = Some(RunningPump { stop, task });
        Ok(())
    }

    pub fn stop_if_idle(&mut self, service: &Mutex<AudioService>) {
        if !self.is_running() {
            return;
        }
        if service
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .stats()
            .active_streams
            == 0
        {
            self.stop();
        }
    }

    pub fn stop(&mut self) {
        if let Some(pump) = self.inner.take() {
            let _ = pump.stop.send(());
            let _ = pump.task.join();
        }
    }

    #[cfg(test)]
    fn thread_id(&self) -> Option<thread::ThreadId> {
        self.inner.as_ref().map(|pump| pump.task.thread().id())
    }
}

impl Drop for AudioPump {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wasos_protocol::{AudioBridge, AudioFormat, AudioSampleFormat, SessionId};

    #[test]
    fn audio_pump_shared() {
        let service = Arc::new(Mutex::new(AudioService::default()));
        let mut pump = AudioPump::new();
        assert!(!pump.is_running());

        let fmt = AudioFormat::new(44_100, 2, AudioSampleFormat::PcmI16).unwrap();
        let s1 = SessionId(1);
        let s2 = SessionId(2);
        let stream1 = service
            .lock()
            .unwrap()
            .open_stream(s1, fmt, 16_384)
            .unwrap();
        pump.start(Arc::clone(&service)).unwrap();
        assert!(pump.is_running());
        let first_thread = pump.thread_id().expect("pump thread running");

        let stream2 = service
            .lock()
            .unwrap()
            .open_stream(s2, fmt, 16_384)
            .unwrap();
        pump.start(Arc::clone(&service)).unwrap();
        assert!(pump.is_running());
        assert_eq!(pump.thread_id(), Some(first_thread));

        {
            let mut audio = service.lock().unwrap();
            audio.write_pcm(s1, stream1, &[0; 8192]).unwrap();
            audio.write_pcm(s2, stream2, &[0; 8192]).unwrap();
        }

        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let (c1, c2) = {
                let audio = service.lock().unwrap();
                (
                    audio.clock_ms(s1, stream1).unwrap(),
                    audio.clock_ms(s2, stream2).unwrap(),
                )
            };
            if c1 >= 20 && c2 >= 20 {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "clocks did not advance: {c1}, {c2}"
            );
            thread::sleep(Duration::from_millis(5));
        }

        assert_eq!(pump.thread_id(), Some(first_thread));
        pump.stop();
        assert!(!pump.is_running());
    }

    #[test]
    fn audio_pump_last_close() {
        let service = Arc::new(Mutex::new(AudioService::default()));
        let mut pump = AudioPump::new();
        let fmt = AudioFormat::new(44_100, 2, AudioSampleFormat::PcmI16).unwrap();
        let s1 = SessionId(1);
        let s2 = SessionId(2);

        let stream1 = service
            .lock()
            .unwrap()
            .open_stream(s1, fmt, 16_384)
            .unwrap();
        pump.start(Arc::clone(&service)).unwrap();
        let stream2 = service
            .lock()
            .unwrap()
            .open_stream(s2, fmt, 16_384)
            .unwrap();
        pump.start(Arc::clone(&service)).unwrap();
        assert!(pump.is_running());

        service.lock().unwrap().close_stream(s1, stream1).unwrap();
        pump.stop_if_idle(&service);
        assert!(pump.is_running());

        service.lock().unwrap().close_stream(s2, stream2).unwrap();
        pump.stop_if_idle(&service);
        assert!(!pump.is_running());
        assert!(pump.thread_id().is_none());

        // Idempotente al repetir stop / stop_if_idle sin flujos activos.
        pump.stop();
        pump.stop_if_idle(&service);
        assert!(!pump.is_running());
        assert!(pump.thread_id().is_none());
    }
}
