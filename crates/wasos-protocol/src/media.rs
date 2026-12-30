//! Contrato multimedia de WasOS (IS03 + MED01).
//!
//! Separa las primitivas de demultiplexado y decodificación de pistas (vídeo H.264/HEVC/VP9/AV1,
//! audio AAC/Opus/MP3), las referencias opacas con generación a planos YUV/RGBA y bloques PCM,
//! y el formato binario de ancho fijo previsto para el control del guest en `MED05`.
//!
//! No cruzan punteros nativos ni rutas de archivo. Todas las longitudes y desplazamientos
//! se comprueban antes de reservar o consumir salida.
//!
//! ## Firmas de control del guest previstas para `MED05` (`wasos_v0`, sin rutas ni píxeles)
//!
//! - `media_open(source_handle: i64) -> i64`: devuelve un identificador opaco `> 0` o un
//!   código negativo `MEDIA_ABI_ERR_*`. Solo acepta una referencia concedida por el host.
//! - `media_info(handle: i64, out_ptr: i32, out_cap: i32) -> i32`: escribe `MediaAbiInfo`
//!   (`MEDIA_ABI_INFO_BYTES` = 48 bytes little-endian) y devuelve `MEDIA_ABI_OK` o error.
//! - `media_set_paused(handle: i64, paused: i32) -> i32`: `0` reproduce, `1` pausa.
//! - `media_set_volume(handle: i64, volume_pct: i32) -> i32`: volumen de `0` a `100`.
//! - `media_video_planes(handle: i64, out_ptr: i32, out_cap: i32) -> i32`: escribe
//!   `MediaAbiVideoPlanes` (`MEDIA_ABI_VIDEO_PLANES_BYTES` = 20 bytes LE: handles GPU
//!   opacos de solo lectura `y`, `u`, `v` y dimensiones `width`, `height`). Al invocarla,
//!   el guest asume el renderizado GPU del vídeo con `gpu_submit` y el host retira la
//!   vista previa automática. Devuelve `MEDIA_ABI_OK`, `MEDIA_ABI_PENDING` o error.
//! - `media_seek(handle: i64, position_ms: i64) -> i32`: avanza la generación e invalida
//!   frames y muestras pendientes de la posición anterior.
//! - `media_poll_frame(handle: i64, out_meta_ptr: i32, out_meta_cap: i32) -> i32`: escribe
//!   `MediaAbiFrameMeta` (`MEDIA_ABI_FRAME_META_BYTES` = 32 bytes LE) y devuelve
//!   `MEDIA_ABI_OK` (0 = frame listo), `MEDIA_ABI_PENDING` (1 = esperar),
//!   `MEDIA_ABI_EOF` (2 = fin de flujo) o un error negativo.
//! - `media_release_frame(handle: i64, lease_id: i64, generation: i64) -> i32`: devuelve
//!   `MEDIA_ABI_OK` al liberar o error si la referencia está caducada o ya fue liberada.
//! - `media_close(handle: i64) -> i32`: cierra la sesión, cancela trabajo y libera cuotas.

mod abi;
mod frames;
mod limits;
mod types;

pub use abi::*;
pub use frames::*;
pub use limits::*;
pub use types::*;
