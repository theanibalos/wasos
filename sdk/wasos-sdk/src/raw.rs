//! Declaraciones crudas de los 20 imports estándar de la ABI `wasos_v1`.
//!
//! El host valida sus firmas en `crates/wasos-worker/src/abi/v1/mod.rs`.
//! Este módulo es interno del SDK; las apps no necesitan escribir `extern "C"` ni `unsafe`.

#[cfg(target_arch = "wasm32")]
#[link(wasm_import_module = "wasos_v1")]
unsafe extern "C" {
    #[cfg(feature = "threads")]
    pub fn thread_spawn(arg: i32) -> i32;
    #[cfg(feature = "threads")]
    pub fn thread_join(id: i32) -> i32;

    // Cola asíncrona única (3)
    pub fn io_submit(sq_ptr: i32, count: i32) -> i32;
    pub fn io_poll(cq_ptr: i32, max_count: i32) -> i32;
    pub fn io_cancel(req_id: i64) -> i32;

    // Handles uniformes (1)
    pub fn handle_close(handle: i64) -> i32;

    // Núcleo síncrono rápido (8)
    pub fn surface_present(ptr: i32, width: i32, height: i32) -> i32;
    pub fn input_poll(out_ptr: i32) -> i32;
    pub fn input_capture(enable: i32) -> i32;
    pub fn gamepad_state(pad: i32, out_ptr: i32) -> i32;
    pub fn time_now_ms() -> i64;
    pub fn random_get(buf_ptr: i32, buf_len: i32) -> i32;
    pub fn log(ptr: i32, len: i32) -> i32;
    pub fn nav_request(ptr: i32, len: i32, mode: i32) -> i32;

    // GPU (5)
    pub fn gpu_caps(out_ptr: i32, out_cap: i32) -> i32;
    pub fn gpu_create(kind: i32, desc_ptr: i32, desc_len: i32) -> i64;
    pub fn gpu_write(
        handle: i64,
        dst_offset: i64,
        data_ptr: i32,
        data_len: i32,
        meta_ptr: i32,
        meta_len: i32,
    ) -> i32;
    pub fn gpu_copy(src: i64, dst: i64, desc_ptr: i32, desc_len: i32) -> i32;
    pub fn gpu_submit(cmd_ptr: i32, cmd_len: i32, flags: i32) -> i64;

    // Audio RT (2)
    pub fn audio_write_pcm(handle: i64, ptr: i32, len: i32) -> i32;
    pub fn audio_clock_ms(handle: i64) -> i64;

    // Media ruta caliente (1)
    pub fn media_ctrl(handle: i64, op: i32, arg0: i64, out_ptr: i32, out_cap: i32) -> i32;
}
