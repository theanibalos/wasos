//! Una imagen pendiente por sesión. La consulta repite los parámetros originales.
use super::{MediaBackend, MediaError, MediaImageJob, SessionId};
use std::collections::BTreeMap;
use std::sync::Arc;

type Output = Result<(u32, u32, Vec<u8>), MediaError>;
pub(super) struct ImageJob {
    bytes: Arc<[u8]>,
    size: (u32, u32),
    job: Box<dyn MediaImageJob>,
}

pub(super) fn decode(
    jobs: &mut BTreeMap<u64, ImageJob>,
    session: SessionId,
    backend: &dyn MediaBackend,
    encoded: &[u8],
    w: u32,
    h: u32,
) -> Output {
    if encoded.is_empty()
        || encoded.len() > 2 * 1024 * 1024
        || !(1..=4096).contains(&w)
        || !(1..=4096).contains(&h)
    {
        return Err(MediaError::InvalidConfig);
    }
    let pending = Ok((0, 0, Vec::new()));
    if let Some(job) = jobs.get_mut(&session.0) {
        let same = job.size == (w, h) && &*job.bytes == encoded;
        let result = match job.job.try_poll() {
            None => {
                return if same {
                    pending
                } else {
                    Err(MediaError::BufferFull)
                };
            }
            Some(result) => result,
        };
        jobs.remove(&session.0);
        if same {
            return result;
        }
    }
    if jobs.len() >= 4 {
        return Err(MediaError::QuotaExceeded);
    }
    let path = backend
        .helper_path()
        .map(|p| p.to_owned())
        .or_else(|| {
            crate::Host::resolve_media_helper_path_with(
                None,
                std::env::current_exe().ok().as_deref(),
            )
        })
        .ok_or(MediaError::Unavailable)?;
    let bytes: Arc<[u8]> = encoded.into();
    let job = backend.spawn_image_decode(session, &path, bytes.clone(), w, h)?;
    jobs.insert(
        session.0,
        ImageJob {
            bytes,
            size: (w, h),
            job,
        },
    );
    pending
}
