//! Operaciones PCM del proveedor multimedia fuera del host.

/// Escala en sitio muestras PCM `f32le` según `volume_pct` (0..=100).
/// Valores `>= 100` dejan el buffer intacto; `0` escribe silencio exacto (`0.0f32`).
pub fn scale_pcm_f32le_in_place(bytes: &mut [u8], volume_pct: u8) {
    if volume_pct >= 100 {
        return;
    }
    let gain = (volume_pct as f32) / 100.0;
    for chunk in bytes.chunks_exact_mut(4) {
        let s = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        let scaled = if volume_pct == 0 { 0.0 } else { s * gain };
        chunk.copy_from_slice(&scaled.to_le_bytes());
    }
}
