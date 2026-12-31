//! Trabajo asíncrono de decodificación de imágenes con cuota compartida de workers.
use crate::{MediaService, decode_image_with_helper};
use std::path::Path;
use std::sync::{
    Arc,
    mpsc::{Receiver, TryRecvError, sync_channel},
};
use std::time::Duration;
use wasos_protocol::{MediaError, SessionId};

const IMAGE_DECODE_MAX_PAYLOAD: usize = 4 * 1024 * 1024;
const IMAGE_DECODE_TIMEOUT: Duration = Duration::from_secs(2);

pub struct ImageDecodeJob {
    result: Receiver<Result<(u32, u32, Vec<u8>), MediaError>>,
}

impl ImageDecodeJob {
    pub fn try_poll(&mut self) -> Option<Result<(u32, u32, Vec<u8>), MediaError>> {
        match self.result.try_recv() {
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err(MediaError::Crashed)),
            Ok(result) => Some(result),
        }
    }
}

impl MediaService {
    pub fn spawn_image_decode(
        &self,
        session: SessionId,
        path: &Path,
        encoded: Arc<[u8]>,
        w: u32,
        h: u32,
    ) -> Result<ImageDecodeJob, MediaError> {
        let worker = self.worker_for(session)?;
        let path = path.to_owned();
        let (tx, result) = sync_channel(1);
        std::thread::Builder::new()
            .name("wasos-image".into())
            .spawn(move || {
                let _worker = worker;
                let _ = tx.send(decode_image_with_helper(
                    &path,
                    &encoded,
                    w,
                    h,
                    IMAGE_DECODE_MAX_PAYLOAD,
                    IMAGE_DECODE_TIMEOUT,
                ));
            })
            .map_err(|_| MediaError::Unavailable)?;
        Ok(ImageDecodeJob { result })
    }
}
